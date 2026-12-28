# Draft Journal Entries — Design Proposal

Date: 2026-11-02

- **Status**: PROPOSED
- **Owner**: accounting maintainers
- **Scope**: general-ledger (contract, impl, entities, migrations)
- **Last reviewed**: 2026-11-02

Purpose: allow a UI user to compose a manual journal entry incrementally and
persist it server-side before it balances, without weakening the immutability
of posted journals. Today `POST /v1/journal-entries` posts atomically and only
accepts complete, balanced payloads (≥2 lines, `total_debit == total_credit`,
OPEN/REOPENED period). A user who has typed one line has nowhere to put it —
the draft exists only in browser memory and is lost on refresh.

## 1. Problem statement

- Manual journal entry is the one posting path a human composes line by line.
- The current contract has no draft state: the first unbalanced keystroke
  cannot be saved anywhere except the client.
- Posted journals are immutable (IAS 8, `accounting_reject_immutable_mutation`,
  audit trail) — drafts must therefore live in a **separate, mutable store**,
  never in the posted tables.
- Consequences today: refresh loses work; no multi-session composition; no
  reviewer/approver handoff; no recovery after a crash.

## 2. Requirements

| # | Requirement |
|---|---|
| R1 | A draft holds entry_date, currency_code, and 1..200 lines with account, side, amount, description |
| R2 | Drafts may be **unbalanced** while being edited; balance is enforced only at post |
| R3 | Drafts are tenant + legal-entity scoped with the same RLS model as the foundation tables |
| R4 | CRUD lifecycle: create, list, read, update, delete — plus a **post** action |
| R5 | Posting a draft runs the **existing** posting validation (≥2 lines, balanced, OPEN period, active accounts) and the existing posting engine; failure keeps the draft intact with the validation errors returned |
| R6 | A posted draft records the resulting `journal_entry_id` and becomes immutable (terminal state) |
| R7 | All draft mutations write audit events (`accounting_audit_events`) with actor and timestamp |
| R8 | Drafts do not affect the trial balance, reports, or period close (they are not financial records) |

Non-goals: editing or deleting posted journals; drafts originating from other
services (invoice/AR/AP stay post-only); offline sync; multi-user realtime
co-editing (single-writer with optimistic locking is enough).

## 3. Data model

New foundation entity (entities crate, generated migration — idempotent,
added to `apply_order.txt`):

```rust
#[table_name = "accounting_journal_entry_drafts"]
pub struct AccountingJournalEntryDraft {
    id: uuid::Uuid,               // primary key
    tenant_id: String,            // RLS scope
    legal_entity_id: uuid::Uuid,  // FK accounting_legal_entities(tenant_id, id)
    entry_date: NaiveDate,
    currency_code: String,        // 3-letter
    status: String,               // DRAFT | POSTED | DISCARDED
    posted_journal_entry_id: Option<uuid::Uuid>, // set by the post action
    created_by: uuid::Uuid,
    updated_by: uuid::Uuid,
    created_at: NaiveDateTime,
    updated_at: NaiveDateTime,
}
```

- **Lines**: child table `accounting_journal_entry_draft_lines`
  (`draft_id`, `line_number`, `account_id`, `side` DEBIT|CREDIT, `amount`
  NUMERIC(19,6), `description`) with tenant-consistent FK and cascade delete.
  Lines are stored **opaque to posting**: the post action validates and
  transforms them into `JournalLineInput`s for the existing engine.
- **Constraints**: `check_valid_draft` (`1..200` lines, amounts > 0, side enum),
  `status` transitions guarded in impl (no direct updates to POSTED/DISCARDED
  drafts beyond the post/discard actions).
- **RLS**: `FORCE ROW LEVEL SECURITY` with the same tenant policy as the other
  foundation tables; the Sesame session contract applies unchanged.

## 4. API surface (additive to the delivered GL contract)

| Method | Path | Purpose |
|---|---|---|
| POST | `/v1/journal-entry-drafts` | Create draft (may be unbalanced) |
| GET | `/v1/journal-entry-drafts` | List drafts (filters: status, from/to date) |
| GET | `/v1/journal-entry-drafts/{id}` | Read draft + ordered lines |
| PUT | `/v1/journal-entry-drafts/{id}` | Replace lines/date/currency (DRAFT only; optimistic lock via `updated_at`) |
| DELETE | `/v1/journal-entry-drafts/{id}` | Delete draft (DRAFT only) |
| POST | `/v1/journal-entry-drafts/{id}/post` | Validate + post via the existing engine; 200 with `{journal_entry_id, entry_number}`; 422 with per-field errors on failure |

- Draft save validation is **soft**: date valid, currency `^[A-Z]{3}$`,
  lines well-formed, amounts > 0 — balance NOT required.
- Post validation is the **existing hard set** reused from
  `post_journal_entry` (balance, ≥2 lines, OPEN/REOPENED period, active
  accounts, currency book consistency). No duplicate logic — the draft post
  action calls the same posting path as the direct endpoint.
- Permissions: `accounting:journal-draft:write` for mutations,
  `accounting:ledger:read` for reads (exact-match, same style as the ledger).

## 5. UI contract (what the addon needs)

- Running difference indicator (`Σ debit − Σ credit`) always visible.
- Save-as-draft button enabled from line 1; **Post** enabled only when
  balanced (client-side mirror of the server rule).
- Resume: list drafts, open one, continue editing.
- Post failure renders the server's validation errors inline; the draft is
  untouched and stays open.
- After a successful post, the UI shows the posted `entry_number` and marks
  the draft POSTED (read-only).

## 6. Acceptance scenarios (UC-JD-*)

Given/When/Then with worked numbers, following the testing-scenario style:

| ID | Scenario | Expectation |
|---|---|---|
| UC-JD-01 | Create draft with 1 line (DEBIT 1010 Cash 1,200.00) | 201, status DRAFT, unbalanced allowed |
| UC-JD-02 | Update draft to 2 balanced lines | 200, lines replaced, updated_at bumped |
| UC-JD-03 | Post a balanced draft in an OPEN period | 200, journal POSTED, `posted_journal_entry_id` set, draft → POSTED |
| UC-JD-04 | Post an unbalanced draft | 422 with balance error; draft remains DRAFT |
| UC-JD-05 | Post into a CLOSED period | 422 `ClosedPeriod`; draft intact |
| UC-JD-06 | Edit/delete a POSTED draft | 409/404 — terminal state immutable |
| UC-JD-07 | Stale-update guard: two writers, one stale `updated_at` | 409 optimistic-lock conflict |
| UC-JD-08 | Tenant isolation: tenant B cannot see tenant A's drafts | 404 / empty list |
| UC-JD-09 | Audit: create/update/post events with actor + timestamps | append-only rows |
| UC-JD-10 | Drafts are invisible to trial balance and reports | unchanged figures |

## 7. Migration & rollout

- New tables via the entities crate → generated idempotent migration in
  `microservices/accounting/migrations/foundation/`, appended to
  `apply_order.txt`; `setup-db.sh` re-applies safely.
- No changes to posted-journal tables; no backfill.
- The direct `POST /v1/journal-entries` path stays unchanged (API-only
  consumers keep post-only semantics).

## 8. Open questions for maintainers

1. **Retention**: auto-discard DRAFTs older than N days (30?) or leave
   forever? (Leaning: explicit discard only, plus an optional TTL job later.)
2. **Approval workflow**: should posting a draft ever require a second actor
   (audit-controls integration)? Proposal scope: no — keep it single-user;
   approval remains a separate future feature.
3. **Draft numbering**: drafts get no document number (only the posted entry
   does) — acceptable?
4. **Period close interplay**: should OPEN-period drafts block closing a
   fiscal period? (Leaning: no — drafts are not financial records.)

## 9. Test coverage matrix

| Area | Existing | To add |
|---|---|---|
| Posting engine reuse | invoice/GL post tests | draft-post happy path + failure modes |
| Draft CRUD | none | UC-JD-01..02, 06..08 |
| Validation | GL boundary tests | UC-JD-04..05 |
| RLS / audit | foundation acceptance SQL | UC-JD-08..09 |
| UI | addon form validation tests | running-balance + enable/disable logic |
