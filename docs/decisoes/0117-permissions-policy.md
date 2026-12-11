# 0117. `Permissions-Policy` por padrão

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0012](0012-protecoes-http-padrao.md), [ADR 0062](0062-alocacoes-por-requisicao.md), [docs/09 §9.4](../09-seguranca.md#94-xss)

## Contexto

Os cabeçalhos de segurança padrão ([ADR 0012](0012-protecoes-http-padrao.md)) já trazem CSP, `nosniff`, `Referrer-Policy`, COOP e HSTS, e a docs/09 deixou o `Permissions-Policy` planejado. Sem ele, um script que passe pela CSP, ou uma página de terceiros num `iframe` que a aplicação libere, pode pedir câmera, microfone ou localização com o nome do site no aviso do navegador. A maioria das aplicações web não usa esses recursos.

## Decisão

1. **Cabeçalho em toda resposta,** inclusive as de erro, pela mesma camada `SecureHeaders`. O valor padrão nega os recursos de hardware e de pagamento: `accelerometer=(), camera=(), geolocation=(), gyroscope=(), magnetometer=(), microphone=(), payment=(), usb=()`.
2. **Configurável em `security.headers.permissions_policy`.** Quem usa um recurso troca o valor (ex.: `geolocation=(self)`), e vazio desliga o cabeçalho. O cabeçalho que a action definir prevalece, como nos demais.
3. **Validado no boot, em todos os ambientes:** um valor que não é cabeçalho válido falha com `RORS-SEC-004`, como os outros de `security.headers`.
4. **Desligar não exige motivo em `allow_insecure`.** O cabeçalho reduz o dano de outra falha, mas não é a proteção principal contra ela, como são a CSP e o CSRF. Exigir um motivo para cada ajuste atrapalharia quem usa os recursos de propósito.
5. **Recursos fora da lista** (`fullscreen`, `autoplay`, `display-capture`…) ficam como o navegador decide. Negá-los quebraria funções comuns, como vídeo em tela cheia.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Negar todos os recursos conhecidos | Quebra tela cheia, reprodução automática e outros usos comuns, e a lista muda a cada versão de navegador |
| Deixar desligado por padrão | Contraria os padrões seguros da docs/17 |

## Consequências

- **Positivas:**
  - câmera, microfone, localização, sensores, pagamento e USB negados sem configuração.
- **Negativas e riscos:**
  - uma aplicação que já usa um desses recursos para de funcionar até liberar o recurso na chave.
- **Migração e compatibilidade:**
  - **incompatível** para quem usa os recursos negados: defina `security.headers.permissions_policy` com o recurso liberado, ou vazio.
