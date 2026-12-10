# focus

Pomodoro sessions and habits of the Philandz Life OS (plan M6). gRPC on `50111`, health on
`http://127.0.0.1:9111/health`. Reached from outside through the gateway at `/api/focus`.

## Run

```bash
cp .env.example .env   # DATABASE_URL, IDENTITY_GRPC_URL
cargo run              # applies ./migrations (shared _sqlx_migrations, versions 202612023xxxxx)
cargo test             # integration tests need DATABASE_URL, they are skipped without it
```

Needs the sibling checkouts `../protobuf` and `../libs` (build.rs prefers them).

## Rules

- **Org scope.** Every call resolves the caller in the org through identity `GetOrgRole`: not a
  member → 404; module `focus` off → `FAILED_PRECONDITION`.
- **Timer on the server.** A session stores `started_at`, `paused_at`, `paused_seconds`,
  `ended_at`; the elapsed time is always computed from the server clock and every response
  carries `server_now`, so a refresh, a sleeping laptop or a wrong phone clock change nothing.
- **One open session per user** (any org), enforced by a unique generated column. A session left
  running past its planned length is closed as `done` at that length on the next read; a pause
  left 12 h is closed at the moment it was paused.
- **Sessions are personal**: list and stats return the caller's own sessions in the org.
  Finishing early counts the time done; cancelled sessions and breaks count no focus minutes.
- **Habits are org items** (ADR-0001): every member sees them; the creator and owner/admin edit
  them and check them in. Goals are `target` per `day` or `week` (`check`, `count`, `duration`).
  Streaks skip rest weekdays and never break on the day (or week) still in progress; they look
  back 400 days. Check-ins can be backfilled one year; value 0 clears a day.
