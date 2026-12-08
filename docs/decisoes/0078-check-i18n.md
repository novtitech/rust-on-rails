# 0078. `rors check i18n`: traduções que faltam e chaves sem uso

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0026](0026-i18n-fluent.md), [ADR 0047](0047-i18n-ts.md), [ADR 0055](0055-check-boundaries.md), [docs/07](../07-cli.md#rors-check-i18n)

## Contexto

O `t!` recusa na compilação uma chave que falte em algum idioma ([ADR 0026](0026-i18n-fluent.md)), mas duas formas de usar as mensagens ficam fora dessa conferência:

- `Locale::text(chave, ..)`, com a chave vinda de dados, que cai no idioma padrão quando a chave falta;
- o `i18n.ts` do React ([ADR 0047](0047-i18n-ts.md)), com o mesmo comportamento no navegador.

Além disso, nada aponta chaves que ninguém usa mais. Os ADRs 0026 e 0047 deixaram o `rors check i18n` para depois.

## Decisão

1. **`rors check i18n [--json]`** lê `config/locales/<idioma>/*.ftl` sem compilar o app, como o `rors check boundaries`:
   - `RORS-I18N-002` (erro): um `.ftl` com erro de sintaxe, com o arquivo e a linha do primeiro erro, ou uma pasta que não é um identificador de idioma. Todos os arquivos com erro são listados;
   - `RORS-I18N-006` (erro, código novo): uma mensagem que existe num idioma e falta em outro, com os idiomas que faltam;
   - `RORS-I18N-007` (aviso, código novo): uma mensagem que não aparece entre aspas (`"chave"`, `'chave'` ou `` `chave` ``) em `src/**/*.rs` nem em `web/src/**` (`ts`, `tsx`, `js`, `jsx`, `vue`, `svelte`), nem é citada por outra mensagem (`{ chave }`).
2. **Saída.** Com erro, sai com código 1; só avisos saem com 0. O `--json` traz `status` (`ok`, `warning` ou `error`), `locales`, `keys`, `errors`, `missing` (`key` e `missing_in`) e `unused`.
3. **A busca por uso é textual, e por isso só avisa.** Uma chave montada em tempo de execução (`locale.text(&format!("status-{s}"), ..)`) não é vista. Os arquivos gerados pelo `rors contracts`, que começam por `// GERADO por \`rors contracts\``, são pulados: o `i18n.ts` cita todas as chaves.
4. **Limites:** 5.000 arquivos e 1 MiB por arquivo; pastas ocultas, `target` e `node_modules` ficam de fora; links simbólicos não são seguidos.
5. **A leitura dos `.ftl` fica no `rors-contract`** (`ftl_catalog`, ao lado do `i18n_ts`), com o mesmo parser e a mesma mensagem de erro de sintaxe do `rors contracts`.
6. **Fora deste incremento:** passo no `rors verify` (o `t!` já cobre o caso comum) e conferência das variáveis entre idiomas para `Locale::text`.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Comando dentro do binário do app (`<app> check i18n`), como o `check sql` | Os `.ftl` e o código estão no disco; compilar o app só para lê-los custa o build inteiro e falha junto com qualquer erro de compilação |
| Chave sem uso como erro | A busca é textual: uma chave montada em tempo de execução seria um falso positivo que bloqueia o CI |
| Analisar o código com `syn` e o TypeScript com um parser | Muito mais código para achar o mesmo literal entre aspas; um comentário com a chave conta como uso, o que só esconde um aviso |

## Consequências

- **Positivas:**
  - traduções incompletas usadas por `Locale::text` ou pelo React aparecem antes da produção, com o código e o arquivo;
  - chaves esquecidas aparecem como aviso, sem bloquear.
- **Negativas e riscos:**
  - um texto entre aspas igual a uma chave (`"menu"`) conta como uso, mesmo que não seja uma tradução;
  - quem quer o comando no CI precisa chamá-lo; o `rors verify` não o roda.
- **Migração e compatibilidade:**
  - comando novo, sem mudança no que existe; `rors_contract::{ftl_catalog, FtlCatalog}` entram na API do `rors-contract`.
