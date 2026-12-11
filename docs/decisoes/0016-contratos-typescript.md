# 0016. Contratos TypeScript: `#[derive(Contract)]`, `contracts.ts` e `routes.ts` (M4.5)

- **Status:** Proposta
- **Data:** 2026-12-07
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/05 §5.2](../05-frontend.md#52-decisão-rors-bridge-como-padrão), [ADR 0015](0015-bridge-servidor.md), [docs/03](../03-arquitetura-interna.md)

## Contexto

O Bridge (ADR 0015) entrega props em JSON ao React. Sem tipos, o TypeScript não confere se a página usa os campos que a action envia, e um campo renomeado no Rust quebra só em produção.

O docs/05 promete que `web/src/generated/` contenha `contracts.ts`, com os tipos de `#[derive(Contract)]`, e `routes.ts`, com as actions e seus parâmetros tipados. Promete também que um TypeScript que não compila contra os tipos novos quebre o build. O docs/03 prevê o crate `rors-contract`.

## Decisão

1. **Crate `rors-contract`**, com:
   - a trait `TsType`, que dá o tipo TypeScript de um tipo Rust **como o serde o escreve em JSON**;
   - a trait `Contract` e o registro `CONTRACTS`, preenchido em tempo de link (`linkme`), como as actions e as migrations;
   - os geradores `contracts_ts` e `routes_ts`.

   O crate não depende de `specta` nem de `ts-rs`. As duas crates mapeiam o tipo Rust, não o JSON. Seria preciso reconciliar atributos do serde de qualquer forma, e a dependência traria uma API pública a mais.
2. **`TsType` para os tipos conhecidos:**

   | Tipo Rust | TypeScript |
   |-----------|------------|
   | `String`, `&str`, `char` | `string` |
   | inteiros | `number` |
   | `f32`/`f64` | `number \| null` (o serde_json escreve `NaN` e infinito como `null`) |
   | `bool` | `boolean` |
   | `Option<T>` | `T \| null` |
   | `Vec<T>`, `VecDeque<T>`, `BTreeSet<T>`, `HashSet<T>`, `[T]`, `[T; N]` | `T[]` (ou `(A \| B)[]` com união) |
   | `HashMap<String, V>`, `BTreeMap<String, V>` | `Record<string, V>` |
   | tuplas de 2 a 4 elementos | `[A, B]` |
   | `Box`, `Arc`, `Rc`, `&T` | o tipo de dentro |
   | `serde_json::Value` | `unknown` |
   | `Id<T>` | `number` |
   | `Timestamp` e `Date` | `string` |
   | `Paginated<T>` | `{ items: T[]; page: number; per_page: number; total: number; total_pages: number }` |

   - Um campo de tipo sem `TsType` não compila. A mensagem (`#[diagnostic::on_unimplemented]`) manda derivar `Contract` no tipo.
   - Inteiros de 64 bits viram `number`, como no `JSON.parse`: acima de 2^53 o JavaScript perde precisão. Quem precisa de valores maiores os serializa como texto.
3. **`#[derive(Contract)]`** gera `TsType` e `Contract` e registra a declaração. Aceita:
   - struct com campos, que vira `export interface`;
   - newtype, que vira `export type X = T`;
   - tupla, que vira `[A, B]`;
   - struct unitária, que vira `null`;
   - enum sem dados, que vira união de textos.

   Respeita os atributos do serde que mudam o JSON:
   - `rename_all` (todas as regras do serde) e `rename` (inclusive `rename(serialize = …)`);
   - `skip` e `skip_serializing`, que tiram o campo;
   - `skip_serializing_if`, que torna o campo opcional (`campo?:`).

   - `transparent`, que vira o tipo do único campo serializado.

   Aceita e ignora as opções que só mudam a leitura (`alias`, `default`, `deserialize_with`, `rename(deserialize = …)`…).
   Qualquer outra opção do serde, inclusive uma que o serde venha a criar, é erro de compilação (`RORS-CONTRACT-005`). A lista é positiva para que o TypeScript nunca descreva um JSON diferente do real. Ficam de fora, por exemplo, `with`, `serialize_with`, `into`, `remote`, `getter` e `untagged`.

   Também aceita:
   - `#[contract(rename = "Nome")]`, que muda o nome em TypeScript;
   - os comentários `///`, que viram JSDoc. Agentes e editores mostram a documentação do campo.

   Ainda não aceita, e falha na compilação com `RORS-CONTRACT-005`:
   - tipos genéricos (chegaram no ADR 0272);
   - `#[serde(flatten)]` (chegou no ADR 0271);
   - enums com dados (chegaram no ADR 0270);
   - enums com `tag`, `untagged` ou `content` (chegaram no ADR 0270).
4. **`contracts.ts`:** todos os contratos do binário, em ordem alfabética, para que o arquivo não mude entre compilações. Dois tipos com o mesmo nome TypeScript são erro (`RORS-CONTRACT-001`), com o caminho Rust dos dois.
5. **`routes.ts`:** uma função por action, agrupada pelos pontos do nome (`products.show` vira `routes.products.show`).
   - A função recebe os parâmetros do path, com tipo, e uma query opcional. Devolve `{ url, method }`, o par URL e método do Inertia 2.1+ (`UrlMethodPair`). A URL sozinha está em `.url`.
   - Os parâmetros passam por `encodeURIComponent`. Num curinga (`{*path}`), cada segmento é codificado e as barras ficam.
   - Um parâmetro vazio, `.` ou `..` lança erro. O `encodeURIComponent` não codifica pontos, e o navegador resolveria `..`, mandando a requisição, com os cookies, para outra rota (*client-side path traversal*).
   - Um nome que é prefixo de outro (`products` e `products.show`), um nome repetido, um segmento vazio ou `__proto__` são erro (`RORS-CONTRACT-002`).
6. **Geração:**
   - `rors contracts` (ou `cargo run -- contracts` no binário da aplicação) grava os dois arquivos em `frontend.generated_dir` (padrão `web/src/generated`). A pasta precisa ser relativa à raiz, sem `.` nem `..`.
   - `--check` só confere e falha com `RORS-CONTRACT-003` se algo estiver desatualizado. `--json` dá a saída estável para agentes.
   - Um arquivo igual ao gerado não é regravado, para não disparar o recarregamento do Vite à toa. A comparação trata `\r\n` como `\n`, porque um checkout no Windows com `autocrlf` converte as quebras de linha.
   - A gravação usa um arquivo temporário e `rename`, para que o Vite nunca leia um arquivo pela metade.
   - Links simbólicos que levem a pasta ou os arquivos para fora da raiz do projeto são recusados (`RORS-CONTRACT-004`).
   - A API é `App::typescript()`, que devolve os arquivos sem gravar e serve para testes.
7. **Fora deste incremento:**
   - geração automática no `rors server` e obrigatória no `rors build`, que ainda não existem;
   - etapa no `rors verify`, que entra com o `web/` (M4.6);
   - `channels.ts`, `i18n.ts`, `api-client.ts` e o OpenAPI;
   - a ferramenta MCP `contracts.get`;
   - genéricos, `flatten` e enums com dados (os enums chegaram no ADR 0270, o `flatten` no ADR 0271 e os genéricos no ADR 0272).

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| `specta` ou `ts-rs` | Mapeiam o tipo Rust, não o JSON do serde; o comportamento com `rename_all`, `skip_serializing_if` e os tipos do framework teria de ser ajustado por fora, e a dependência entra na API pública |
| Gerar a partir de um JSON Schema (`schemars`) | Mais uma dependência e um passo intermediário; o schema também não traz os nomes das rotas |
| Rotas como strings (`"/products/" + id`) | Sem verificação: uma rota renomeada só quebra em produção |
| Gerar no `build.rs` | O `build.rs` roda antes da compilação dos tipos; os contratos só existem no binário compilado |

## Consequências

- **Positivas:**
  - o TypeScript confere as props e as rotas contra o código Rust;
  - renomear um campo ou uma rota quebra a compilação do frontend, não a página em produção;
  - agentes leem os contratos e as rotas num só arquivo, com a documentação dos campos.
- **Negativas e riscos:**
  - os arquivos gerados precisam ser regenerados e versionados. O `--check` existe para o CI, mas a etapa automática no `verify` só chega com o `web/`;
  - os casos não suportados (genéricos, `flatten`, enums com dados) obrigam, por enquanto, a declarar tipos concretos de props (os três foram aceitos depois, nos ADRs 0270, 0271 e 0272).
- **Migração e compatibilidade:**
  - nada muda para quem não usa `#[derive(Contract)]`;
  - a chave nova `frontend.generated_dir` tem padrão;
  - o `routes.ts` usa os nomes das actions, que já precisavam ser únicos.
