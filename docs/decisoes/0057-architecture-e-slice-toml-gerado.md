# 0057. `[architecture]` no `rors.toml` e `slice.toml` gerado

- **Status:** Proposta
- **Data:** 2026-12-07
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0055](0055-check-boundaries.md), [docs/02 §2.4](../02-analise-arquitetural.md#24-regras-de-fronteira-verificadas-por-rors-check-boundaries), [docs/06](../06-estrutura-de-pastas.md), [docs/07](../07-cli.md), [ADR 0009](0009-servidor-mcp-do-projeto.md)

## Contexto

O ADR 0055 deixou de fora duas coisas:

- **`[architecture] enforce_boundaries`.** A seção continuou reservada, e o `rors verify` sempre avisava localmente e falhava só no CI. Quem quer as fronteiras como regra dura na própria máquina não tinha como pedir. Quem as aplica de outro jeito, por exemplo num projeto legado em migração, também não tinha como desligar a falha no CI.
- **O `slice.toml` gerado.** O `rors generate slice` não criava o manifesto, então `level`, `depends_on` e `public` ficavam escondidos até alguém ler o docs/02.

## Decisão

1. **`architecture.enforce_boundaries`** decide quando uma violação `RORS-ARCH-*` falha o `rors verify`:
   - `true`: falha sempre, localmente e no CI;
   - `false`: só aviso, inclusive no CI;
   - ausente: o comportamento do ADR 0055 (aviso localmente, falha no CI).
2. **`architecture.default_slice_level`** (1 a 5, padrão 1) é o `level` do `slice.toml` criado pelos geradores de fatia (item 6).
3. **As duas chaves são lidas só do `rors.toml`.** Elas não vêm de `config/*.toml` nem de `RORS__ARCHITECTURE__*`, pelo mesmo motivo das chaves `ai.*` (ADR 0009): afrouxar uma regra é decisão humana no arquivo revisado, não de uma variável de ambiente ao alcance do agente. A seção continua em `RESERVED_SECTIONS`, porque o framework em tempo de execução não a usa. As chaves entram no `KEY_DOCS` (`rors config explain`).
4. **Valor inválido falha fechado**, com o código novo `RORS-ARCH-007`, que aparece no motivo da etapa `boundaries`:
   - `rors.toml` ilegível, `architecture` que não é seção ou `enforce_boundaries` que não é booleano: as fronteiras são exigidas (`true`);
   - `default_slice_level` fora de 1 a 5: usa 1;
   - chave desconhecida: só aviso.
   Sem violações, um `[architecture]` inválido deixa a etapa em aviso, para que o erro não passe despercebido.
5. **O `rors new` grava `enforce_boundaries = true`.** Um projeto novo nasce sem violações e as mantém assim, mesmo antes do CI.
6. **Todo gerador que cria uma fatia cria `src/features/<fatia>/slice.toml`** com `name` e `level`: `rors new` (a `home`), `generate slice`, `model`, `resource`, `scaffold` e `auth` (a `accounts`). `depends_on` e `public` vêm comentados, com o efeito de deixá-los ausentes, porque a falta deles mantém o padrão permissivo do ADR 0055. Como todo gerador, não sobrescreve um arquivo que já existe.
7. **Fora deste incremento:** a regra 5 do docs/02 (erro de build quando a fatia vira crate). O `generate api` não cria fatia: usa a do Record, que já tem o manifesto quando foi gerada.

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| Ler `[architecture]` de todas as camadas de configuração | `RORS__ARCHITECTURE__ENFORCE_BOUNDARIES=false` desligaria a regra no CI sem passar por revisão |
| Booleano com padrão `true` para todos | Projetos existentes passariam a falhar localmente de uma vez. O `rors new` grava `true`, e o padrão sem chave continua o do ADR 0055 |
| Gerar `slice.toml` com `depends_on = []` e `public = []` | Listas vazias proíbem tudo: a primeira reexportação quebraria o `check` sem que ninguém tivesse decidido isso |

## Consequências

- **Positivas:**
  - a fronteira pode ser regra dura ou só aviso, por decisão registrada;
  - o manifesto da fatia passa a ser visível desde a criação;
  - um valor inválido nunca afrouxa a regra.
- **Negativas e riscos:**
  - fatias criadas antes desta versão continuam sem `slice.toml`, que é opcional.
- **Migração e compatibilidade:**
  - projetos sem `[architecture]` mantêm o comportamento do ADR 0055;
  - o `rors new` passa a gravar `[architecture]` e `src/features/home/slice.toml`; os geradores que criam fatia criam um arquivo a mais;
  - código novo `RORS-ARCH-007`.
