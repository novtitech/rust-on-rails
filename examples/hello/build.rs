//! Recompila quando um arquivo `.ftl` é criado ou apagado em `config/locales` (as mudanças em
//! arquivos existentes já são acompanhadas por `rors::locales!()` e `t!`).

fn main() {
    println!("cargo::rerun-if-changed=config/locales");
}
