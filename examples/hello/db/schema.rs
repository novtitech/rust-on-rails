// GERADO por `db migrate` a partir do banco (sqlite). Não edite: rode `rors db schema`.
// Lido por `sql!` na compilação; incluído como módulo, define `SCHEMA` (ADR 0008).
rors::schema! {
    audit_entries {
        id -> BigInt [primary_key],
        message -> Text,
        created_at -> Timestamp,
        updated_at -> Timestamp,
    }

    categories {
        id -> BigInt [primary_key],
        name -> Text [unique],
        slug -> Text [unique],
        description -> Text [null],
        created_at -> Timestamp,
        updated_at -> Timestamp,
        parent_id -> BigInt [null, references categories(id)],
    }

    products {
        id -> BigInt [primary_key],
        name -> Text,
        slug -> Text [unique],
        price_cents -> BigInt,
        created_at -> Timestamp,
        updated_at -> Timestamp,
    }

    rors_audits {
        id -> BigInt [primary_key],
        table_name -> Text,
        record_id -> BigInt,
        action -> Text,
        columns -> Text,
        actor -> Text [null],
        created_at -> Timestamp,
    }

    rors_cache {
        id -> BigInt [primary_key],
        cache_key -> Text [unique],
        value -> Text,
        expires_at -> BigInt,
    }

    rors_idempotency {
        id -> BigInt [primary_key],
        scope -> Text [unique],
        request_hash -> Text,
        state -> Text,
        status -> BigInt [null],
        headers -> Text [null],
        body -> Binary [null],
        expires_at -> BigInt,
    }

    rors_job_schedules {
        id -> BigInt [primary_key],
        name -> Text [unique],
        last_run_at -> BigInt,
    }

    rors_jobs {
        id -> BigInt [primary_key],
        queue -> Text,
        name -> Text,
        payload -> Text,
        attempts -> BigInt,
        max_attempts -> BigInt,
        run_at -> BigInt,
        locked_at -> BigInt [null],
        locked_by -> Text [null],
        last_error -> Text [null],
        failed_at -> BigInt [null],
        created_at -> BigInt,
        unique_key -> Text [null, unique],
        unique_until -> BigInt [null],
        priority -> BigInt,
        tenant_id -> BigInt [null],
    }

    rors_sessions {
        id -> BigInt [primary_key],
        token_hash -> Text [unique],
        subject -> Text [null],
        data -> Text,
        created_at -> BigInt,
        last_seen_at -> BigInt,
    }
}
