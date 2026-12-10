//! `#[derive(RedactedDebug)]` (ADR 0191): o `Debug` mostra `[FILTERED]` no lugar dos campos
//! sensíveis, marcados com `#[sensitive]` ou pelo nome, e convive com o `#[derive(Record)]`.

use rors::prelude::*;

/// Dados fictícios.
#[derive(RedactedDebug, Record, Clone)]
#[record(table = "contas_de_teste")]
pub struct Account {
    pub id: Id<Account>,
    pub email: String,
    pub password_hash: String,
    pub api_token: String,
    #[sensitive]
    pub phone: String,
    #[sensitive(false)]
    pub token_count: i64,
}

#[derive(RedactedDebug)]
pub struct Cpf(#[sensitive] pub String);

#[test]
fn debug_hides_sensitive_fields_and_keeps_the_rest() {
    let account = Account {
        id: Id::new(7),
        email: "ana@example.com".into(),
        password_hash: "$argon2id$segredo".into(),
        api_token: "rors_pat_segredo".into(),
        phone: "+55 11 90000-0000".into(),
        token_count: 3,
    };
    let shown = format!("{account:?}");
    // As mensagens não repetem a saída: se o teste falhar, é justamente porque ela tem um segredo.
    assert!(!shown.contains("segredo") && !shown.contains("90000"), "o Debug mostrou um campo `#[sensitive]`");
    assert!(
        shown.contains("password_hash: [FILTERED]") && shown.contains("phone: [FILTERED]"),
        "os campos `#[sensitive]` aparecem como [FILTERED]"
    );
    assert!(
        shown.contains("email: \"ana@example.com\"") && shown.contains("token_count: 3"),
        "os campos comuns aparecem com o valor"
    );
    assert_eq!(format!("{:?}", Cpf("123.456.789-09".into())), "Cpf([FILTERED])");
    assert!(!format!("{account:#?}").contains("segredo"), "o formato alternativo também filtra");
}
