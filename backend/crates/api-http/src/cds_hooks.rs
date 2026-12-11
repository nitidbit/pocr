//! CDS Hooks HTTP handlers — the integration point with the EHR.
//!
//! Two invocation styles are served:
//!
//! - `POST /cds-services/randomization` — the Epic flow. One service for all
//!   studies; the study and arm are identified by the Epic OPA criteria ID
//!   (the "locator") in the request extension, and a card is returned only
//!   when the assigned arm matches that locator.
//! - `POST /cds-services/{study_id}` — the EHR-agnostic flow. One service per
//!   open study, advertised in discovery; the card always names the assigned
//!   arm. Any standards-compliant CDS client (e.g. the public CDS Hooks
//!   sandbox) can call it.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use serde_json::json;
use tracing::{error, info, warn};
use uuid::Uuid;

use pocr_core::cds_hooks::{
    Card, CdsHookRequest, CdsHookResponse, CdsServiceDescriptor, CdsServiceDiscovery, Indicator,
    Source,
};
use pocr_core::environment::Environment;
use pocr_core::error::RandomizationError;
use pocr_core::random::{Randomization, RandomizationRequest};
use pocr_core::study::Study;

use crate::AppState;
use crate::error::ApiError;

/// A `200` CDS Hooks response carrying cards.
type CardResponse = (StatusCode, Json<CdsHookResponse>);

/// Prefetch template shared by every advertised service. Keys are
/// lowercase; the EHR echoes them back as the `prefetch` object's keys.
fn prefetch_template() -> serde_json::Value {
    json!({
        "patient": "Patient/{{context.patientId}}",
        "encounter": "Encounter/{{context.encounterId}}",
        "user": "{{context.userId}}"
    })
}

/// `GET /cds-services` — CDS Hooks service discovery.
///
/// Advertises the Epic locator service and, when
/// [`CdsSettings::list_studies_in_discovery`](crate::CdsSettings) is on, one
/// service per open (not closed) study, whose `id` is the study UUID.
pub async fn discover_services(State(state): State<AppState>) -> impl IntoResponse {
    let mut services = vec![CdsServiceDescriptor {
        hook: "patient-view".to_string(),
        title: "Randomization Service".to_string(),
        description: "Service to provide randomization assignments for clinical trials".to_string(),
        id: "randomization".to_string(),
        prefetch: Some(prefetch_template()),
    }];

    if !state.cds.list_studies_in_discovery {
        return Json(CdsServiceDiscovery { services });
    }

    match state.study_repo.list_open().await {
        Ok(studies) => services.extend(studies.into_iter().map(|study| CdsServiceDescriptor {
            hook: "patient-view".to_string(),
            title: format!("Randomize: {}", study.name),
            description: format!(
                "Randomization assignment for study \"{}\" ({})",
                study.name,
                study.status.as_str()
            ),
            id: study.id.to_string(),
            prefetch: Some(prefetch_template()),
        })),
        // Discovery must stay up even if the store is not: the Epic service
        // does not depend on this list.
        Err(e) => warn!(error = %e, "could not list studies for discovery"),
    }

    Json(CdsServiceDiscovery { services })
}

/// Resolves the deployment environment from the request's `fhirServer`, or
/// builds the informational response to return when it is not recognized.
///
/// Fails closed: an unknown or missing instance is refused before any state is
/// touched, so a test instance can never randomize into production data.
fn resolve_environment(
    state: &AppState,
    request: &CdsHookRequest,
) -> Result<Environment, CardResponse> {
    state
        .environment_map
        .resolve(request.fhir_server.as_deref())
        .map_err(|e| {
            warn!(error = %e, "rejecting randomization from unrecognized fhirServer");
            info_response(
                "Unrecognized environment",
                "This EHR instance is not configured for randomization.",
            )
        })
}

/// Builds the randomization request the core service expects from a CDS
/// Hooks invocation.
fn randomization_request(request: &CdsHookRequest, locator: Option<u64>) -> RandomizationRequest {
    RandomizationRequest {
        locator,
        patient_id: request.context.patient_id.clone(),
        encounter_id: request.context.encounter_id.clone(),
        user_id: request.context.user_id.clone(),
        fhir_server: request.fhir_server.clone(),
        context: request.prefetch.clone(),
    }
}

/// `POST /cds-services/randomization` — Executes randomization via CDS Hooks.
pub async fn randomize(
    State(state): State<AppState>,
    Json(request): Json<CdsHookRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let environment = match resolve_environment(&state, &request) {
        Ok(environment) => environment,
        Err(response) => return Ok(response),
    };

    let Some(locator) = extract_locator(&request) else {
        warn!("CDS Hooks request missing locator");
        return Ok(info_response(
            "No locator found",
            "Request did not contain a valid study locator.",
        ));
    };

    let Some(study) = find_study(&state, locator).await? else {
        warn!(locator, "No study found for locator");
        return Err(ApiError::PreconditionFailed(
            "No study configured for this locator".to_string(),
        ));
    };

    let result = state
        .randomization_service
        .randomize(
            &study,
            environment,
            &randomization_request(&request, Some(locator)),
        )
        .await;

    match result {
        // Lifecycle gate rejections are expected, not errors: surface them as
        // an informational card rather than a 500.
        Err(e @ (RandomizationError::StudyNotActive | RandomizationError::StudyClosed)) => {
            info!(study_id = %study.id, %environment, reason = %e, "randomization gated");
            Ok(info_response("Randomization unavailable", &e.to_string()))
        }
        Ok(randomization) => assignment_response(&study, &randomization, locator),
        Err(e) => {
            // The cause is logged with its chain when the 500 is rendered.
            error!(study_id = %study.id, "randomization failed");
            Err(ApiError::internal(e))
        }
    }
}

/// `POST /cds-services/{study_id}` — Randomizes into a specific study.
///
/// EHR-agnostic: no vendor extension is read and there is no locator gate,
/// so the returned card always names the assigned arm.
pub async fn randomize_study(
    State(state): State<AppState>,
    Path(study_id): Path<Uuid>,
    Json(request): Json<CdsHookRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let environment = match resolve_environment(&state, &request) {
        Ok(environment) => environment,
        Err(response) => return Ok(response),
    };

    let Some(study) = find_study_by_id(&state, &study_id).await? else {
        warn!(%study_id, "CDS Hooks request for unknown study");
        return Ok(info_response(
            "Unknown study",
            "No study is configured for this service.",
        ));
    };

    let result = state
        .randomization_service
        .randomize(&study, environment, &randomization_request(&request, None))
        .await;

    match result {
        Err(e @ (RandomizationError::StudyNotActive | RandomizationError::StudyClosed)) => {
            info!(study_id = %study.id, %environment, reason = %e, "randomization gated");
            Ok(info_response("Randomization unavailable", &e.to_string()))
        }
        Ok(randomization) => {
            info!(
                study_id = %study.id,
                arm_id = %randomization.arm.id,
                "Randomization issued"
            );
            Ok(card_response(assignment_card(&study, &randomization)))
        }
        Err(e) => {
            // The cause is logged with its chain when the 500 is rendered.
            error!(study_id = %study.id, "randomization failed");
            Err(ApiError::internal(e))
        }
    }
}

/// Finds a study by ID, preferring the cache over the repository.
///
/// Cache failures and misses fall back to the repository and repopulate the
/// cache best-effort.
async fn find_study_by_id(state: &AppState, study_id: &Uuid) -> Result<Option<Study>, ApiError> {
    if let Ok(Some(study)) = state.study_cache.get_cached_study(study_id).await {
        return Ok(Some(study));
    }
    let study = state.study_repo.find_by_id(study_id).await?;
    if let Some(study) = &study {
        let _ = state.study_cache.cache_study(study).await;
    }
    Ok(study)
}

/// Finds the study bound to `locator`, preferring the cache over the repository.
///
/// Cache failures and misses fall back to the repository and repopulate the
/// cache best-effort.
async fn find_study(state: &AppState, locator: u64) -> Result<Option<Study>, ApiError> {
    if let Ok(Some(study_id)) = state.study_cache.get_study_id_for_locator(locator).await {
        return find_study_by_id(state, &study_id).await;
    }

    let study = state.study_repo.find_by_locator(locator).await?;
    if let Some(study) = &study {
        let _ = state
            .study_cache
            .cache_locator_mapping(locator, &study.id)
            .await;
        let _ = state.study_cache.cache_study(study).await;
    }
    Ok(study)
}

/// Builds the card announcing `randomization`, gated on the request locator.
///
/// The patient is only "randomized" for this request when the assigned arm maps
/// to the locator that triggered it. An arm with no locator, or one bound to a
/// different locator, yields no card: the clinician sees nothing.
fn assignment_response(
    study: &Study,
    randomization: &Randomization,
    locator: u64,
) -> Result<CardResponse, ApiError> {
    let Some(arm_locator) = randomization.arm.locator else {
        info!(
            study_id = %study.id,
            arm_id = %randomization.arm.id,
            "Assigned arm has no locator — no card"
        );
        return Err(ApiError::PreconditionFailed(
            "Assigned arm has no locator".to_string(),
        ));
    };

    if arm_locator != locator {
        info!(
            study_id = %study.id,
            arm_id = %randomization.arm.id,
            arm_locator,
            request_locator = locator,
            "Assigned arm is for a different locator — no card"
        );
        return Err(ApiError::PreconditionFailed(
            "Assigned arm is for a different locator".to_string(),
        ));
    }

    info!(
        study_id = %study.id,
        arm_id = %randomization.arm.id,
        "Randomization issued"
    );

    Ok(card_response(assignment_card(study, randomization)))
}

/// Wraps one card in a `200` CDS Hooks response.
fn card_response(card: Card) -> CardResponse {
    (StatusCode::OK, Json(CdsHookResponse { cards: vec![card] }))
}

/// Wraps an informational card in a `200` CDS Hooks response.
fn info_response(summary: &str, detail: &str) -> CardResponse {
    card_response(info_card(summary, detail))
}

/// Builds the card announcing a randomization assignment.
fn assignment_card(study: &Study, randomization: &Randomization) -> Card {
    Card {
        uuid: Some(randomization.id.to_string()),
        summary: format!("Randomized: {}", randomization.arm.name),
        detail: Some(format!(
            "Study: {}\nArm: {} (ratio {})\nAssignment ID: {}",
            study.name, randomization.arm.name, randomization.arm.ratio, randomization.id
        )),
        indicator: Indicator::Warning,
        source: Source {
            label: "POCR".to_string(),
            url: Some("https://randomization.ucsf.edu".to_string()),
            icon: None,
            topic: None,
        },
        suggestions: None,
        links: None,
    }
}

/// Extracts the Epic locator ID from the CDS Hooks request extension.
fn extract_locator(request: &CdsHookRequest) -> Option<u64> {
    // Epic sends locator in extension as criteria-id
    request
        .extension
        .as_ref()?
        .get("com.epic.cdshooks.request.criteria-id")?
        .as_str()
        .and_then(|s| s.parse::<u64>().ok())
        .or_else(|| {
            // Fallback: try numeric value directly
            request
                .extension
                .as_ref()?
                .get("com.epic.cdshooks.request.criteria-id")?
                .as_u64()
        })
}

/// Builds an informational card with no assignment.
fn info_card(summary: &str, detail: &str) -> Card {
    Card {
        uuid: None,
        summary: summary.to_string(),
        detail: Some(detail.to_string()),
        indicator: Indicator::Info,
        source: Source {
            label: "POCR".to_string(),
            url: None,
            icon: None,
            topic: None,
        },
        suggestions: None,
        links: None,
    }
}
