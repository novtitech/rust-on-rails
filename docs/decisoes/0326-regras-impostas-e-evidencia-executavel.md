# 0326. Regras impostas por checagem e achados de revisão com evidência executável

- **Status:** Proposta
- **Data:** 2026-12-10
- **Relacionados:** [ADR 0002](0002-governanca-com-agentes-de-ia.md), [`.claude/README.md`](../../.claude/README.md), [`.claude/referencias/formato-de-achados.md`](../../.claude/referencias/formato-de-achados.md), [`.claude/referencias/contratos.md`](../../.claude/referencias/contratos.md), skills `corrigindo-recorrencia` e `avaliando-impacto`; adaptado de skills do [pstack](https://github.com/cursor/plugins/tree/main/pstack) (MIT)

## Contexto

A governança da [ADR 0002](0002-governanca-com-agentes-de-ia.md) é formada em boa parte por texto: rules, skills e as regras do `AGENTS.md`. Texto não falha quando um agente o ignora, e boa parte do trabalho no repositório é feita por agentes que só veem os arquivos que abriram. Não havia um mapa de quais regras alguma coisa impõe e quais dependem de alguém lembrar.

Na revisão, o `validador-achados` só executava código "se possível", e o relatório não dizia como cada achado tinha sido provado. Um achado bem escrito e um achado reproduzido pesavam igual. As skills `verificando-pronto` e `implementando-funcionalidade` mantinham duas tabelas de contratos quase iguais, que se afastariam com o tempo.

## Decisão

Adotamos três práticas:

1. **Imposição antes de texto.** Quando um erro se repete (duas ocorrências ou mais), corrigimos no nível mais alto que funciona: arquitetura, tipo, lint ou teste com mensagem que diz o conserto e, por último, texto. A nova checagem precisa ser vista falhando sobre o erro real. A skill `corrigindo-recorrencia` conduz o processo, e a tabela "Regras e o que as impõe" do `.claude/README.md` mostra o estado de cada regra.
2. **Evidência com nível declarado.** Todo achado de revisão declara um nível de 1 (afirmado) a 5 (reproduzido no app). Crítica e Alta exigem execução (nível 4), feita pelo `validador-achados` numa worktree temporária; quando executar é inviável, valem um caminho de falha demonstrado (nível 3) e o motivo. Achados graves sem essa evidência aparecem como "Não provado": não decidem o veredito sozinhos, mas o autor responde a cada um antes do merge. A regra fica só em `formato-de-achados.md`; skills e agentes apontam para ela.
3. **Impacto fora do diff.** A skill `avaliando-impacto` procura o que uma mudança quebra além do diff, nas superfícies próprias do framework: formatos JSON, migrations, templates, configuração, macros e `linkme`, fachada. Ela também prova por execução o fato do qual a segurança da mudança depende.

Os contratos públicos passam a ter uma fonte única, `.claude/referencias/contratos.md`, com a coluna "Imposto por".

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| Instalar o plugin pstack inteiro | Feito para o Cursor (nomes de ferramentas, caminhos, modelos de outros fornecedores), em inglês e com dezenas de skills fora do escopo; o comportamento mudaria sem revisão (mesmo motivo da ADR 0002) |
| Acrescentar mais regras em texto | É o modo de falha que esta decisão corrige |
| Exigir execução para todos os achados | Custo alto para Média e Baixa, que o nível 2 já sustenta |
| Criar lints novos já neste PR (`print_stdout`, `cast_possible_truncation`) | Não há duas ocorrências registradas; eles ficam marcados como candidatos na tabela |

## Consequências

- Positivas: fica visível que regra depende só de revisão. Erros repetidos param de virar texto novo. Revisões trazem a prova junto e têm menos falsos positivos. A tabela de contratos deixa de existir em duplicata.
- Negativas e riscos: reproduzir achados Críticos e Altos deixa a revisão mais lenta e consome compilação na worktree temporária (mitigado ao reaproveitar o `target/`). A tabela de imposição precisa ser atualizada a cada checagem nova.
- Migração e compatibilidade: nenhuma mudança de código. Revisões em andamento seguem o formato novo a partir do merge. Quando o catálogo de códigos de erro (`rors_core::errors`) chegar a `develop`, a regra 3 do `AGENTS.md` passa de "só revisão" a imposta por teste, e a tabela deve ser atualizada.
