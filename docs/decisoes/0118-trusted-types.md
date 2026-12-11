# 0118. Trusted Types opcionais na CSP

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0012](0012-protecoes-http-padrao.md), [ADR 0117](0117-permissions-policy.md), [docs/09 §9.4](../09-seguranca.md#94-xss)

## Contexto

A tabela de XSS da docs/09 prevê Trusted Types opcionais. Com a diretiva `require-trusted-types-for 'script'`, o navegador recusa texto em pontos de injeção de DOM (`innerHTML`, `eval`, `setTimeout` com texto, `script.src`) que não venha de uma política de Trusted Types. Isso fecha o XSS baseado em DOM, que a CSP por nonce não cobre. Muitas bibliotecas de frontend ainda escrevem HTML direto, por isso a diretiva não pode vir ligada sem o desenvolvedor conferir.

## Decisão

1. **`security.headers.trusted_types`** (padrão `false`) acrescenta `; require-trusted-types-for 'script'` ao fim da CSP configurada, também nas respostas de erro. Se a CSP já tem a diretiva, nada é acrescentado.
2. **Ligado sem CSP, o boot falha** com `RORS-SEC-004`: a diretiva só existe dentro da CSP, e ligar a opção sem efeito daria uma falsa sensação de proteção.
3. **A chave fica em `[security.headers]`,** junto da CSP que ela altera. A docs/09 citava `security.trusted_types` e foi corrigida.
4. **Desligado por padrão,** como a docs/09 já previa. Ligar é um ajuste do frontend, não uma proteção que se desliga.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Ligado por padrão | Quebra bibliotecas comuns e o HMR do Vite sem aviso |
| Modo só de relatório (`Content-Security-Policy-Report-Only`) | Depende do endpoint de relatório, ainda planejado; pode vir com ele |

## Consequências

- **Positivas:**
  - proteção contra XSS de DOM com uma chave.
- **Negativas e riscos:**
  - quem liga precisa criar políticas de Trusted Types para o código que monta HTML.
- **Migração e compatibilidade:**
  - chave nova, desligada por padrão; nada muda sem ela.
