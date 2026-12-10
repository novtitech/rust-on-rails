# 0130. `CODEOWNERS` gerado das zonas protegidas

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0126](0126-agents-md-da-fatia.md), [ADR 0129](0129-zonas-protegidas.md), [docs/14 §14.7](../14-ia-nativa.md#zonas-protegidas-e-aprovação-humana)

## Contexto

O [ADR 0129](0129-zonas-protegidas.md) faz o `rors verify` falhar sem `Approved-By:` nas zonas protegidas, mas o trailer é texto e quem escreve o commit pode forjá-lo. A garantia real é a revisão obrigatória do PR, e a docs/14 §14.7 prevê o `CODEOWNERS` gerado a partir das zonas. Manter as duas listas à mão faz uma esquecer a outra.

## Decisão

1. **`ai.protected.owners`,** lista de revisores (`@pessoa`, `@org/time` ou e-mail), lida só do `rors.toml`. Valor com espaço, `#` ou sem `@` gera aviso `RORS-AI-003` e é ignorado.
2. **O `rors ai sync` mantém um bloco em `.github/CODEOWNERS`,** entre `# rors:begin protected` e `# rors:end protected`, com uma linha por zona: `/rors.toml` e cada `ai.protected.paths` (ancorado na raiz com `/`, exceto os que começam com `**/`), todas para os revisores. O arquivo é criado se não existe; se existe sem o bloco, o bloco vai ao fim, porque no `CODEOWNERS` vale a última regra que casa e as zonas devem prevalecer. O resto do arquivo não é tocado. Sem `owners`, o bloco sai.
3. **A etapa `context` do `rors verify` avisa com `RORS-AI-017`** quando o bloco não corresponde ao `rors.toml`.
4. **`ai.protected.patterns` fica fora do `CODEOWNERS`:** ele só sabe de caminhos. Para trechos, valem o `Approved-By:` e a etapa `protected`.

Ligar a regra de revisão obrigatória por code owners no repositório continua decisão humana, fora do `rors`.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Gerar o `CODEOWNERS` inteiro | Apagaria as regras que o time já tem |
| Bloco no começo do arquivo | Uma regra ampla do time (`* @time`) depois dele anularia as zonas |
| Falhar o `verify` com o bloco desatualizado | É derivado do `rors.toml`, que já é zona protegida; o aviso basta para lembrar o `sync` |

## Consequências

- **Positivas:**
  - as zonas protegidas passam a exigir a revisão das pessoas certas no PR, sem uma segunda lista para manter.
- **Negativas e riscos:**
  - o efeito depende de o repositório exigir revisão de code owners na proteção do ramo.
- **Migração e compatibilidade:**
  - nada muda sem `owners`; o `rors ai sync --json` passa a listar o `.github/CODEOWNERS` quando o grava.
