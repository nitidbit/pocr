//! HTTP API routes and handlers for the POCR engine.
//!
//! [`app`] assembles the full [`Router`] over an [`AppState`]; [`ApiError`]
//! maps handler failures to JSON error responses.

mod cds_hooks;
mod datasets;
mod error;
mod extractors;
mod health;
mod me;
mod members;
mod randomizations;
mod sharing;
mod studies;
mod system;

use std::fmt;
use std::path::Path;
use std::sync::Arc;

use axum::Router;
use axum::extract::FromRef;
use axum::http::{HeaderValue, Method, header};
use axum::routing::{get, post};
use tower_http::cors::{AllowOrigin, CorsLayer};
use tower_http::trace::TraceLayer;

use pocr_core::environment::EnvironmentMap;
use pocr_core::ports::{
    AuditRepository, BlockCacheRepository, HealthCheckable, LocatorRepository,
    RandomizationRepository, RandomizationService, StudyCache, StudyRepository,
    UserStudyRepository,
};

pub use datasets::{DatasetsState, router as datasets_router};
pub use error::ApiError;

use crate::randomizations::{count_randomizations, list_randomizations};
use crate::studies::{create_study, get_study, list_studies};

/// Shared application state passed to all handlers.
///
/// Cloned per request, so every field is cheap to clone.
#[derive(Clone)]
pub struct AppState {
    /// Persistent study storage.
    pub study_repo: Arc<dyn StudyRepository>,
    /// Persistent randomization records.
    pub randomization_repo: Arc<dyn RandomizationRepository>,
    /// Cache of generated permuted blocks.
    pub block_cache: Arc<dyn BlockCacheRepository>,
    /// Study membership storage.
    pub user_study_repo: Arc<dyn UserStudyRepository>,
    /// Append-only audit trail of study mutations.
    pub audit_repo: Arc<dyn AuditRepository>,
    /// Mapping from Epic locator IDs to studies.
    pub locator_repo: Arc<dyn LocatorRepository>,
    /// Executes randomization requests against a study.
    pub randomization_service: Arc<dyn RandomizationService>,
    /// Cache of study bodies and locator mappings.
    pub study_cache: Arc<dyn StudyCache>,
    /// Maps CDS Hooks `fhirServer` URL prefixes to deployment environments.
    ///
    /// Resolution fails closed on unknown or missing URLs.
    pub environment_map: Arc<EnvironmentMap>,
    /// PostgreSQL connectivity probe for health checks.
    pub pg_health: Arc<dyn HealthCheckable>,
    /// Redis connectivity probe for health checks.
    pub redis_health: Arc<dyn HealthCheckable>,
    /// JWT secret for study sharing tokens.
    pub jwt_secret: Arc<str>,
    /// Path to the TLS certificate PEM file, if one is configured.
    pub cert_path: Option<Arc<Path>>,
    /// Dependencies of the dataset routes.
    pub datasets: datasets::DatasetsState,
    /// Server start time, used to report uptime.
    pub started_at: std::time::Instant,
    /// Deployment options for the CDS Hooks routes.
    pub cds: CdsSettings,
}

/// Deployment options for the CDS Hooks routes. The defaults suit a real
/// EHR install: no CORS and no per-study entries in discovery.
#[derive(Debug, Clone, Default)]
pub struct CdsSettings {
    /// Browser origins allowed to call `/cds-services` (from `CDS_CORS_ORIGINS`).
    pub cors_origins: CorsOrigins,
    /// Whether discovery lists one service per open study (from
    /// `CDS_DISCOVERY_LIST_STUDIES`). The per-study endpoint works either way.
    pub list_studies_in_discovery: bool,
}

/// Which browser origins may call the CDS Hooks routes.
///
/// EHRs such as Epic call server-to-server and never need CORS; only
/// browser-based clients (e.g. the public CDS Hooks sandbox) do.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum CorsOrigins {
    /// No CORS headers at all.
    #[default]
    None,
    /// Any origin (`*`). Never appropriate for a server holding real data.
    Any,
    /// Exactly these origins.
    List(Vec<HeaderValue>),
}

impl CorsOrigins {
    /// Parse a comma-separated origin list. Unset or blank means
    /// [`CorsOrigins::None`]; a lone `*` means [`CorsOrigins::Any`].
    /// Entries that are not valid header values are skipped with a warning.
    pub fn parse(raw: Option<&str>) -> Self {
        let entries: Vec<&str> = raw
            .unwrap_or_default()
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        match entries.as_slice() {
            [] => CorsOrigins::None,
            ["*"] => CorsOrigins::Any,
            _ => CorsOrigins::List(
                entries
                    .into_iter()
                    .filter_map(|origin| {
                        let value = HeaderValue::from_str(origin.trim_end_matches('/')).ok();
                        if value.is_none() {
                            tracing::warn!(origin, "ignoring invalid CDS_CORS_ORIGINS entry");
                        }
                        value
                    })
                    .collect(),
            ),
        }
    }

    /// The CORS layer for these origins, or `None` when CORS is disabled.
    fn layer(&self) -> Option<CorsLayer> {
        let allow_origin = match self {
            CorsOrigins::None => return None,
            CorsOrigins::Any => AllowOrigin::any(),
            CorsOrigins::List(origins) => AllowOrigin::list(origins.iter().cloned()),
        };
        // No cookies are used on these routes, so credentials stay disallowed.
        // Private Network Access lets a public page (the sandbox) reach a
        // server on localhost or an internal address.
        Some(
            CorsLayer::new()
                .allow_origin(allow_origin)
                .allow_methods([Method::GET, Method::POST])
                .allow_headers([header::AUTHORIZATION, header::CONTENT_TYPE])
                .allow_private_network(true),
        )
    }
}

impl fmt::Debug for AppState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AppState").finish_non_exhaustive()
    }
}

impl FromRef<AppState> for datasets::DatasetsState {
    fn from_ref(input: &AppState) -> Self {
        input.datasets.clone()
    }
}

/// Builds the full application router with shared state.
pub fn app(state: AppState) -> Router {
    let cds_cors = state.cds.cors_origins.layer();

    let api_v1 = Router::new()
        .route("/studies", get(list_studies).post(create_study))
        .route(
            "/studies/{id}",
            get(get_study)
                .put(studies::update_study)
                .delete(studies::delete_study),
        )
        .route("/studies/{id}/transition", post(studies::transition_study))
        .route(
            "/studies/{id}/nonproduction",
            axum::routing::delete(studies::purge_nonproduction),
        )
        .route(
            "/studies/{id}/arms/{arm_id}/locator",
            axum::routing::put(studies::set_arm_locator),
        )
        .route(
            "/studies/{id}/arms/ratios",
            axum::routing::put(studies::update_ratios),
        )
        .route(
            "/studies/{id}/members",
            get(members::list).post(members::add),
        )
        .route(
            "/studies/{id}/members/{email}",
            axum::routing::put(members::update_role).delete(members::remove),
        )
        .route("/studies/{id}/share", post(sharing::share_study))
        .route("/studies/join", post(sharing::join_study))
        .route("/studies/{id}/audit", get(studies::list_audit))
        .route(
            "/studies/{study_id}/randomizations",
            get(list_randomizations),
        )
        .route(
            "/studies/{study_id}/randomizations/counts",
            get(count_randomizations),
        )
        .route("/system/status", get(system::get_system_status))
        .merge(datasets::router());

    let mut cds = Router::new()
        .route("/cds-services", get(cds_hooks::discover_services))
        .route("/cds-services/randomization", post(cds_hooks::randomize))
        .route("/cds-services/{study_id}", post(cds_hooks::randomize_study));
    if let Some(cors) = cds_cors {
        cds = cds.layer(cors);
    }

    Router::new()
        .route("/health/live", get(health::live))
        .route("/health/ready", get(health::ready))
        .route("/api/me", get(me::get_me))
        .nest("/api/v1", api_v1)
        .merge(cds)
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cors_origins_unset_or_blank_is_none() {
        assert_eq!(CorsOrigins::parse(None), CorsOrigins::None);
        assert_eq!(CorsOrigins::parse(Some(" , ")), CorsOrigins::None);
    }

    #[test]
    fn cors_origins_star_is_any() {
        assert_eq!(CorsOrigins::parse(Some(" * ")), CorsOrigins::Any);
    }

    #[test]
    fn cors_origins_list_is_trimmed() {
        assert_eq!(
            CorsOrigins::parse(Some("https://sandbox.cds-hooks.org/, https://demo.example")),
            CorsOrigins::List(vec![
                HeaderValue::from_static("https://sandbox.cds-hooks.org"),
                HeaderValue::from_static("https://demo.example"),
            ])
        );
    }
}
