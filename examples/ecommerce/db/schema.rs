// GERADO por `db migrate` a partir do banco (postgres). Não edite: rode `rors db schema`.
// Lido por `sql!` na compilação; incluído como módulo, define `SCHEMA` (ADR 0008).
rors::schema! {
    cart_items {
        id -> BigInt [primary_key],
        user_id -> BigInt [references users(id)],
        product_id -> BigInt [references products(id)],
        quantity -> Integer,
        created_at -> Timestamp,
        updated_at -> Timestamp,
    }

    categories {
        id -> BigInt [primary_key],
        name -> Varchar(255),
        slug -> Varchar(255) [unique],
        created_at -> Timestamp,
        updated_at -> Timestamp,
    }

    order_items {
        id -> BigInt [primary_key],
        order_id -> BigInt [references orders(id)],
        product_id -> BigInt [references products(id)],
        quantity -> Integer,
        unit_price_cents -> Integer,
        created_at -> Timestamp,
        updated_at -> Timestamp,
    }

    orders {
        id -> BigInt [primary_key],
        user_id -> BigInt [references users(id)],
        status -> Varchar(255),
        total_cents -> Integer,
        created_at -> Timestamp,
        updated_at -> Timestamp,
    }

    password_resets {
        id -> BigInt [primary_key],
        user_id -> BigInt [references users(id)],
        token_hash -> Varchar(255) [unique],
        expires_at -> BigInt,
        created_at -> Timestamp,
        updated_at -> Timestamp,
    }

    products {
        id -> BigInt [primary_key],
        category_id -> BigInt [references categories(id)],
        name -> Varchar(255),
        slug -> Varchar(255) [unique],
        description -> Text,
        price_cents -> Integer,
        stock -> Integer,
        active -> Bool,
        created_at -> Timestamp,
        updated_at -> Timestamp,
    }

    rors_job_schedules {
        id -> BigInt [primary_key],
        name -> Varchar(255) [unique],
        last_run_at -> BigInt,
    }

    rors_jobs {
        id -> BigInt [primary_key],
        queue -> Varchar(255),
        name -> Varchar(255),
        payload -> Text,
        attempts -> BigInt,
        max_attempts -> BigInt,
        run_at -> BigInt,
        locked_at -> BigInt [null],
        locked_by -> Varchar(255) [null],
        last_error -> Text [null],
        failed_at -> BigInt [null],
        created_at -> BigInt,
        unique_key -> Varchar(255) [null, unique],
        unique_until -> BigInt [null],
    }

    rors_sessions {
        id -> BigInt [primary_key],
        token_hash -> Varchar(255) [unique],
        subject -> Text [null],
        data -> Text,
        created_at -> BigInt,
        last_seen_at -> BigInt,
    }

    users {
        id -> BigInt [primary_key],
        email -> Varchar(255) [unique],
        password_hash -> Varchar(255),
        password_version -> BigInt,
        created_at -> Timestamp,
        updated_at -> Timestamp,
        admin -> Bool,
    }
}
