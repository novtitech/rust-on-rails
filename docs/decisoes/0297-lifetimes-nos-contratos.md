# 0297. Lifetimes nos contratos

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/05](../05-frontend.md), [ADR 0016](0016-contratos-typescript.md), [ADR 0272](0272-genericos-nos-contratos.md)

## Contexto

O ADR 0272 aceitou parâmetros de tipo no `#[derive(Contract)]` e deixou os lifetimes de fora. Por isso, props montadas com empréstimos dos dados já carregados (`name: &'a str`, `tags: Vec<Cow<'a, str>>`) eram recusadas com `RORS-CONTRACT-005`. Para gerar o contrato, a action precisava copiar cada texto para uma struct com `String`. O serde serializa os empréstimos igual aos dados próprios, então o JSON não muda.

## Decisão

1. **O derive aceita lifetimes** numa struct ou num enum, sozinhos ou junto de parâmetros de tipo (`ProductCardRef<'a>`, `Labeled<'a, 'b: 'a, T>`), também com limites entre eles.
2. **O TypeScript e o JSON Schema não têm lifetimes:**
   - a declaração sai sem eles (`export interface ProductCardRef`, `export type Labeled<T>`);
   - um uso leva só os argumentos de tipo (`Labeled<number>`);
   - um tipo só com lifetimes é referenciado por `$ref` no JSON Schema, como um tipo sem parâmetros.
3. **O registro do contrato usa `'static` no lugar de cada lifetime.** O `'static` cumpre qualquer limite entre lifetimes, e os `impl` de `TsType` e `Contract` são genéricos sobre eles. Os limites entre lifetimes ficam na definição, e o Rust os deduz nos `impl`.
4. **O `Cow<'_, T>` ganha `TsType`,** com o tipo e o esquema de `T`, como o `&T` já tinha: `Cow<'a, str>` é `string`.
5. **Continuam recusados, com `RORS-CONTRACT-005`:**
   - um parâmetro de tipo com limite, também de lifetime (`T: 'a`);
   - um `where`;
   - um parâmetro `const`;
   - um padrão (`T = u32`).

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Continuar recusando e pedir `String` nas props | Uma cópia por texto em cada resposta, só para o derive aceitar o tipo |
| Aceitar `T: 'a` registrando o marcador com `'static` | O marcador cumpriria o limite, mas a regra dos limites no derive ficaria com exceções; o costume de pôr os limites nos `impl` continua valendo |

## Consequências

- **Positivas:**
  - as props podem emprestar os textos dos Records carregados, sem cópia;
  - o `contracts.ts` dos tipos sem lifetime não muda.
- **Negativas:**
  - nenhuma no TypeScript: o lifetime só existe no Rust.

## Verificação

- **Teste de ponta a ponta** (`examples/hello/tests/contracts.rs`): `contracts_with_lifetimes_are_declared_without_them` confere:
  - as declarações de `ProductCardRef<'a>` (com `&'a str` e `Vec<Cow<'a, str>>`), de `Labeled<'a, 'b: 'a, T>` e de `ShelfProps<'a>`, que usa os dois;
  - uma declaração só por tipo;
  - o JSON do serde com empréstimos;
  - o `$ref` e o esquema inline com o argumento de tipo.
- **Teste unitário** (`rors-macros/src/contract.rs`): `unsupported_shapes_are_compile_errors_with_a_code` aceita os lifetimes, também com limite entre eles, e recusa `T: 'a`.
- **O `contracts.ts` inteiro do `hello`** passa no `tsc --noEmit --strict`.
- **Provas de falha:**
  - com os lifetimes recusados de novo, o teste unitário falha;
  - com o registro usando o próprio lifetime em vez de `'static`, o teste de ponta a ponta não compila (`use of undeclared lifetime name`);
  - sem o `TsType` do `Cow`, ele não compila (`` `Cow<'a, str>` não tem tipo TypeScript ``).
- **Os limites entre lifetimes:** repeti-los nos `impl` não é necessário; com só os nomes, o tipo `Labeled<'a, 'b: 'a, T>` compila, e o derive usa só os nomes.
