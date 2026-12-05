---
paths:
  - "**/tests/**/*.rs"
  - "crates/**/*.rs"
  - "examples/**/*.rs"
---
# Testes

- Toda mudança de comportamento chega com teste que **falharia sem ela**. Bug corrigido = teste de regressão que reproduz o bug.
- Teste primeiro quando possível: escreva, veja falhar pelo motivo certo, implemente.
- Comportamento observável do framework (HTTP, erros, config, boot) é testado de ponta a ponta com `rors::testing::TestApp` em `examples/hello/tests/`; esse app é o contrato do framework.
- Lógica pura: testes unitários no próprio módulo (`#[cfg(test)] mod tests`).
- Teste o caminho de erro tanto quanto o de sucesso: status, `code` do problem+json e mensagem.
- Testes determinísticos e independentes: sem rede externa, sem relógio real (use durações curtas e configuráveis), sem depender de ordem, portas fixas ou arquivos fora de `tempfile`. Rodam em Linux e Windows.
- Nomes descrevem o comportamento: `boot_fails_when_a_required_service_is_missing`.
- Em testes, `unwrap`/`expect` são aceitos; prefira `expect("contexto")` quando ajudar o diagnóstico.
- Nunca marque teste como `#[ignore]` nem apague asserções para "passar" o CI; corrija a causa ou documente no PR com issue de acompanhamento.
- Lógica com muitas entradas possíveis (parsers, validação, durações, slug) é candidata a teste de propriedade (`proptest`).
