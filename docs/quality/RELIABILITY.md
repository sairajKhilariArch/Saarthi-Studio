# Reliability

## Measured

- Provider circuits: tracked models, open circuits, consecutive failures, opens
  and retry window, read from `breaker.rs` for every scope.
- Missions created in the last seven days.
- Failed and cancelled mission tasks.
- The latest engineering check status and its age.

## Failure handling that already exists

Retries live in missions and runs; the provider client uses a circuit breaker
with a cooldown and a probe; the supervisor settles a stalled mission instead of
looping. Quality reports those counters and does not add a second retry loop.

## Safety rule

Nothing in this module retries a write. Fault scenarios that involve writes use
a temporary database and assert that a refused write left the stored row intact.
