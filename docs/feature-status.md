# POCR Feature Status — Code-Verified

**Date:** 2026-07-24
**Method:** Each item from the inherited product/status doc was audited against the actual codebase (frontend, HTTP API, domain core, and integrations) at commit `49802e2`. "Previous status" is what the inherited doc claimed; "Verified status" is what the code shows.

**Updated 2026-10-19:** items 5, 11, and 13, the findings list, and the priority order were corrected for later changes to the edge configuration and deployment files.

> Numbering matches the source doc for easy cross-reference (there is no #9; the list jumps from 8 to 10).
>
> **See also:** [external-dev-guide.md](dev/external-dev-guide.md) — per-item paths for developing each feature without Epic/UCSF-internal access (same numbering).

**Sprint history (added 2026-07-28, per the project manager):** Sprint 1 covered items 12, 13, and 14; Sprint 2 covered items 1 and 3. Those are five of the eight items flagged ⚠️ below — for them, the mismatch is best read as the inherited doc *predating the sprint work* (staleness), not as the doc being wrong when written. The remaining ⚠️ items (2, 11, 16) still have no in-repo explanation for their claims.

**Legend:** ✅ built · 🟢 substantially built (minor gaps) · 🟡 partially built · ❌ not started · ⚠️ inherited doc status did not match the code

---

## 1. Study management / admin portal (MVP) 🟢⚠️

**Description:** Centralized UI to configure studies, capture context, monitor enrollments, and manage reporting (alternative to REDCap).

**Previous status:** "Scoping needed; pinned for later. Requirements gathering planned."

**Sprint history:** Sprint 2 work — which explains the gap between "scoping needed" and what the code shows. The inherited status predates the sprint.

**Verified status: Substantially built — far beyond scoping.** Studies list, detail, create wizard, activation/lifecycle controls, and per-study monitoring are all wired to a real backend API (`/api/v1/studies` CRUD + transition + share/join), with a typed client (`frontend/src/api/client.ts`) and TanStack Query. No mock data in production paths.

Known gaps:
- The create wizard **silently discards** Team & Timeline and IRB/protocol fields (PI, coordinator, statistician, sites, dates, target enrollment, IRB number, protocol link) — collected and shown on the review step, but `CreateStudyRequest` has no fields for them (`frontend/src/routes/_app/studies/new.tsx`).
- The "Configuration" tab is read-only; randomization config cannot be edited after creation, and name/description editing isn't surfaced in the UI.
- Reports, Users, Context, and Strata pages are "Coming soon" placeholders.

## 2. Enhanced monitoring and analytics 🟡⚠️

**Description:** Real-time dashboards and alerts for randomization firing, parity checks, and study progress.

**Previous status:** "Recognized need. CSV export exists; admin portal needs being explored."

**Verified status: Monitoring page is real; CSV export claim is false.**
- Built: per-study monitor tab with arm counts/percentages, dataset reports (for example demographic balance with SMD, when a dataset is attached and synced; see #3), and recent randomizations — all from live endpoints (`frontend/src/routes/_app/studies/$studyId/monitor.tsx`). System health page (PG/Redis status + latency, TLS cert expiry) polling every 30s.
- **CSV export of assignments does not exist.** Attached datasets do download as CSV (`GET /studies/{id}/datasets/{name}/download`), limited to the roles in the dataset's `allow_download`.
- No alerts of any kind; no true real-time (30s stale-time, no push/refetch on the monitor).

## 3. Caboodle integration (Epic EDW) 🟡⚠️

**Description:** Push randomization and context data to Caboodle with configurable tables for native site reporting.

**Previous status:** "Planned. Initial connectivity targeted in short term."

**Sprint history:** Sprint 2 work. Note the implication: what the sprint actually delivered is the *pull*-direction demographics sync described below, so either the team deliberately reinterpreted this item or the doc's push-to-Caboodle description is off — worth confirming with the manager which direction is the actual requirement.

**Verified status: Built in the OPPOSITE direction (pull), as a general "datasets" mechanism (November 2026).** A dataset is a named Caboodle stored procedure defined in a catalog on disk (`backend/datasets/`, loaded by `infra-datasets`). `pocr-sync` sends each attached study's randomizations and context to the procedure (MS-SQL via tiberius, `infra-caboodle`) and stores the result as a snapshot in Postgres; the API and the study's **Datasets** tab serve snapshots, per-arm reports, and CSV downloads. Demographics is the first shipped dataset and replaced the old `patient_demographics` pipeline and `/balance` endpoint. **Nothing pushes randomization data to Caboodle.**

Improved since the first audit: TLS certificates are validated unless `CABOODLE_TRUST_SERVER_CERTIFICATE=true`, connections and procedures have timeouts, and there are unit tests plus Postgres- and SQL Server-backed tests (which need disposable databases and are ignored by default). `pocr-sync` ships in the engine image and is a profiled `sync` service in the root `compose.yaml`.

Remaining gaps: `pocr-sync` is still one-shot with no built-in scheduler (run it from cron or a systemd timer; [DEPLOYMENT.md](DEPLOYMENT.md) section 4), no retries, and the `deploy/` install neither mounts a catalog nor defines the `sync` service, so datasets are off there.

## 4. Default context capture + easy mapper 🟡

**Description:** Always capture a standardized set of FHIR/encounter fields by default; simple mapping tools for study-required context.

**Previous status:** "Priority agreed. Encounter ID→CSN mapping started; flowsheet support not built."

**Verified status: Default capture is implemented; the mapper UI is not.** Every randomization records `epic_patient_id`, `epic_csn` (extracted from prefetch by Epic OID suffix), and `epic_user_id` (`backend/crates/core/src/random/request.rs`; migration 0005). Study-specific context mapping exists as JSON-pointer FHIR paths on strata (`core/src/random/stratum.rs`).

Caveats: extraction is best-effort — missing identifiers become silent `NULL`s rather than errors; the "Context Configuration" and "Strata Management" UIs are placeholders; suspected bug: strata use capitalized context keys (`"Patient"`) while Epic prefetch keys are lowercase (`"patient"`) — needs verification. Flowsheet stratification: see #17.

## 5. Non-EHR randomization channels (contact center / Salesforce) ❌

**Previous status:** "Pilot planned (1-week Salesforce); configuration scaffolding needed."

**Verified status: Matches doc — zero code.** No Salesforce/contact-center code anywhere. Important prerequisite: there is **no direct REST randomize endpoint** — the CDS Hooks endpoints (`POST /cds-services/randomization`, and `POST /cds-services/{study_id}` when `CDS_DISCOVERY_LIST_STUDIES` is on) are the *only* randomization entry points, so any non-EHR channel requires new API surface first.

## 6. REDCap integration options ❌

**Previous status:** "Under active investigation; latency characterized."

**Verified status: Consistent — zero REDCap code, config, or docs in the repo.** Any investigation/latency work happened outside this codebase.

## 7. Adaptive randomization ❌

**Previous status:** "Conceptual; possible but not implemented."

**Verified status: Confirmed not implemented.** Strategies are `Simple` (weighted draw) and `Block` (permuted block via atomic Redis Lua consume); stratification is orthogonal config on either (`backend/crates/core/src/study.rs`, `random/block.rs`). No minimization, covariate- or response-adaptive code.

⚠️ Cleanup note: frontend types advertise `StratifiedBlock` and `Minimization` strategies and a `ClusterId` key that **do not exist in the backend** (`frontend/src/lib/types/randomization.ts`).

## 8. Blinded randomization workflows ❌

**Previous status:** "Gap identified; formal design pending."

**Verified status: Confirmed absent.** No blinding concept anywhere. Assignments are cleartext in the CDS card ("Randomized: {arm}") and in every read endpoint; stored roles are never used to mask visibility.

## 10. A/B BPA experimentation framework ❌

**Previous status:** "Not implemented."

**Verified status: Confirmed.** No variant tooling, no clickthrough/acknowledgment tracking. Card/suggestion UUIDs are modeled per CDS spec but there is **no `/cds-services/{id}/feedback` endpoint** and nothing consumes acceptance events.

## 11. Non-Epic EHR support via CDS Hooks 🟡⚠️

**Previous status:** "Reflection service in progress; public sandbox testing underway."

**Verified status: Partial — one EHR-neutral endpoint; the rest is Epic-specific.** `POST /cds-services/{study_id}` (`api-http/src/cds_hooks.rs`) reads no vendor extension: the study is in the URL and the card always names the assigned arm. It is always served; `CDS_DISCOVERY_LIST_STUDIES` only controls whether discovery lists it. The public CDS Hooks sandbox randomizes through it.

Still Epic-specific: the main endpoint `POST /cds-services/randomization` finds the study and arm from `com.epic.cdshooks.request.criteria-id`; the recorded patient, CSN, and user identifiers are extracted by Epic conventions (`EXTERNAL` type text, CSN OID suffix) and stored as `epic_*` keys in `randomization_context`, which are silently absent on other EHRs (the FHIR patient, encounter, and user IDs and the FHIR server are recorded on any EHR); datasets, including balance demographics, come only from Caboodle (#3); only `patient-view` is advertised; the assignment card links to `https://randomization.ucsf.edu`. The environment map (`FHIR_ENV_MAP`) is a generic URL-prefix match. `fhirAuthorization` is modeled but never used — there is **no FHIR client at all** (prefetch-only). No Cerner/Athena-specific code.

## 12. Performance, scaling, and reliability 🟡⚠️

**Previous status:** "Preliminary server-side latency metrics collected; stress testing planned."

**Sprint history:** Sprint 1 work. The tracing infrastructure below is plausibly what the sprint delivered; the "latency metrics collected" claim likely refers to ad-hoc measurement outside the repo, since nothing in-repo collects metrics.

**Verified status: Overstated.** Structured tracing (tower-http request spans, JSON logs) exists, but there is **no metrics system** — no `/metrics` endpoint, no histograms, no Prometheus/OTel — and **no load tests or benchmarks** anywhere in the repo. The only latency numbers are point-in-time PG/Redis ping probes on `/system/status`.

Reliability note: the authoritative within-block allocation pointer lives in a **single Redis instance** (no Sentinel/Cluster/replication); losing Redis without a snapshot loses current block positions.

## 13. Security and identity management 🟡⚠️

**Previous status:** "Encryption added; signed/encrypted tokens implemented. Login/role-based access still needed."

**Sprint history:** Sprint 1 work — the Vouch/OIDC login below is presumably the sprint deliverable, and the doc's "login still needed" was written before or during that sprint. Authorization enforcement remains open regardless.

**Verified status: Login exists (doc stale); authorization is the top gap (worse than doc implies).**
- **Login:** implemented at the edge — Vouch OAuth/OIDC behind nginx; the engine trusts the `X-Vouch-User` header (`api-http/src/extractors.rs`). Debug builds auto-authenticate as `"system"`.
- **Tokens:** "signed/encrypted" is really HS256-**signed** study-share links only (7-day expiry, readable claims, `sharing.rs`). Not session auth, not encrypted.
- **Authorization: absent.** Roles (`owner`/`member`) are stored but **never enforced** — `get/update/delete/transition/purge/set_arm_locator/share`, `list_randomizations`, and `get_balance` do no membership checks. Any authenticated user who knows a study UUID can read or mutate it. An approved enforcement design (2026-07-16, in git history under the removed `docs/superpowers/specs/`) is unimplemented.
- **Edge:** `/api/` and the console require a login (nginx `auth_request` to Vouch), and nginx overwrites any client-supplied `X-Vouch-User`. `/cds-services` has no login and the engine does not verify Epic's signed JWT ([security-concerns.md](security-concerns.md) S2); nginx limits it to the addresses in `CDS_ALLOW_FROM`.
- **Deploy:** both compose files supply `JWT_SECRET` and `FHIR_ENV_MAP` (the release bundle, `deploy/compose.yaml`, through a secret file and `.env`). No OAuth client secret is committed in this repository (`vouch/config.yml` leaves it blank).

## 14. Public "satellite" demo endpoint 🟡⚠️

**Previous status:** "Proposed; feasible; not yet hosted."

**Sprint history:** Sprint 1 work — consistent with the audit finding that a satellite was already running by 2026-07-10. "Not yet hosted" predates the sprint.

**Verified status: One was already running.** A 2026-07-10 design spec (git history) documents a live satellite stack (nginx + vouch + service + redis, images under `andrewdrobinson/ucsf`) on UCSF host `qccrndlap701`, maintained in a separate repo. Whether it is *publicly* reachable is unconfirmed, but "not yet hosted" was wrong when the doc was written.

## 15. Enhanced error handling for FHIR gaps 🟡

**Previous status:** "Identified as desired; not yet implemented."

**Verified status: Partially implemented, deliberately layered.**
- Fail-closed with clinician-visible CDS cards: unknown/missing `fhirServer` environment, missing Epic locator, and lifecycle-gate rejections all return HTTP 200 + informational cards (`api-http/src/cds_hooks.rs`).
- Missing *required* randomization keys raise typed `MissingField` errors — but currently surface to Epic as bare **500s**, not friendly cards.
- Missing *audit* identifiers (CSN, patient, user) go silently `NULL` — exactly the troubleshooting gap this item describes.
- No notifications/inbox infrastructure anywhere (no email, webhooks, queues, or alerting).

## 16. Study reporting UI and parity tools 🟡⚠️

**Previous status:** "Specs to be defined. CSV export exists."

**Verified status: Parity is built, as dataset reports; assignment CSV is not.** `GET /studies/{id}/dataset-reports` returns a table-1 per attached dataset report: per-arm mean±SD for continuous variables, counts/percentages for categorical ones, optional max pairwise SMD (`smd: true` in the report definition), and small-cell suppression. The shipped Demographics report covers age, sex, race, ethnicity, language, insurance, smoking status, and BMI. It replaced `GET /studies/{id}/balance`, is well tested, and is rendered on the monitor tab; it needs the Caboodle dataset sync (#3). Attached datasets download as CSV for permitted roles. **CSV export of assignments does not exist**; the Reports page is a placeholder.

## 17. Flowsheet row support for stratification (not MVP) ❌

**Previous status:** "Not built."

**Verified status: Confirmed.** Flowsheet data appears only in the offline Caboodle reporting pull (BMI, hardcoded Epic row id `14`) — never in the randomization path. Also related: `FhirPath` works as a *stratum* mapping but is `NotImplemented` as a *unit* key (`core/src/random/unit.rs`).

---

## Findings not in the original doc

- **gRPC is a dead path:** the empty `crates/api-grpc` stub was removed in November 2026, but the root `compose.yaml` (UCSF's deployment) still publishes nginx's gRPC TLS port `:1443`, and nginx still has a `grpc.conf.template`, which proxy into nothing. The release bundle publishes only 443.
- **Frontend/backend contract drift:** study statuses (`inactive` vs backend `paused`/`closed`), phantom randomization strategies (#7), and the wizard's dropped fields (#1) indicate the API contract and UI evolved separately.
- **Legacy migration tool:** `backend/apps/migrate` is a one-shot, idempotent Redis→Postgres ETL from the legacy engine (UUID v4→v7, manifest-tracked) with a good operator README — relevant if data ever needs re-migrating from the UCSF deployment.

## Suggested priority order

1. **Authorization enforcement** (#13) — highest-risk gap for a clinical-trial system; approved design already exists in git history.
2. **Verify Epic's CDS Hooks JWT** (#13, security-concerns S2) — so `/cds-services` no longer depends on an address allow-list.
3. **Create-wizard data loss** (#1) — silently dropped IRB/team/timeline fields will surprise study teams.
4. **CSV export** (#2/#16) — small scope, closes the doc's most-repeated false claim.
