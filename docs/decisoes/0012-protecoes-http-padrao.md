# 0012. Proteções HTTP padrão: CSRF por origem e cabeçalhos com CSP por nonce (M4.1)

- **Status:** Proposta
- **Data:** 2026-12-07
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/09](../09-seguranca.md), [docs/08](../08-sistema-web.md#82-middleware), [docs/17](../17-configuracao-e-modularidade.md#176-desativar-proteções-de-segurança-permitido-mas-nunca-silencioso), [ADR 0009](0009-servidor-mcp-do-projeto.md)

## Contexto

O documento 09 promete proteção contra CSRF em quatro camadas (Fetch Metadata, verificação de origem, token sincronizado e cookies) e CSP estrita com nonce. O documento 17 exige que desligar uma proteção em produção deixe um motivo escrito em arquivo versionado. Até aqui o `rors-web` não aplicava nenhuma dessas proteções: uma action `POST` aceitava requisições de qualquer site, e as respostas saíam sem cabeçalhos de segurança.

O token sincronizado e os cookies dependem de sessões, que chegam com a autenticação (`rors g auth`). As duas primeiras camadas não dependem de estado: os navegadores atuais enviam `Sec-Fetch-Site` em toda requisição, e `Origin` em toda requisição que muda estado. O Go 1.25 adotou o mesmo algoritmo (`http.CrossOriginProtection`), e a OWASP o recomenda como defesa principal quando não há sessão.

## Decisão

1. **Seção `[security]`.** `security` deixa de ser seção reservada e passa a ser interpretada:

   ```toml
   [security.csrf]
   enabled = true
   trusted_origins = ["https://admin.exemplo.com"]

   [[security.csrf.skip]]
   path = "/webhooks"
   reason = "assinado por HMAC"

   [security.headers]
   enabled = true
   csp = "default-src 'self'; script-src 'nonce-{nonce}' 'strict-dynamic'; …"
   hsts = "max-age=63072000; includeSubDomains"
   referrer_policy = "strict-origin-when-cross-origin"

   [security.allow_insecure]
   csrf = ""      # motivo para desligar em produção; vazio = não pode
   headers = ""
   csp = ""
   ```

   Todas as chaves estão em `KEY_DOCS`.
2. **CSRF sem estado, camadas 1 e 2 do docs/09 §9.3.** Para `POST`, `PUT`, `PATCH` e `DELETE`, as regras são avaliadas nesta ordem:
   - passam o path isento (`skip`, por segmento: `/webhooks` cobre `/webhooks/stripe`, mas não `/webhooks-x`) e um `Origin` em `trusted_origins`;
   - passa `Authorization: Bearer` **sem** `Cookie`: sem credencial ambiente não há CSRF. Com cookie a verificação continua, para que um CORS permissivo no futuro não transforme a isenção em bypass. Essa regra e a isenção por path não existem no Go;
   - com `Sec-Fetch-Site`, só passam `same-origin` e `none`. `same-site` é recusado, porque um subdomínio não é confiável por padrão;
   - sem `Sec-Fetch-Site`, `Origin` precisa ter o mesmo `host[:porta]` do `Host` (ou do `:authority`, em HTTP/2), e `Origin: null` é recusado;
   - sem nenhum dos dois cabeçalhos, a requisição passa: não veio de um navegador, que é o único que envia credenciais sozinho.

   A recusa é `403` em problem+json com `RORS-SEC-002`. Como no Go, só `GET`, `HEAD` e `OPTIONS` não são verificados, por isso actions de consulta não podem mudar estado. Qualquer outro método, inclusive `TRACE` e métodos desconhecidos, é verificado.
3. **Cabeçalhos em toda resposta**, inclusive nas de erro (`403`, `404`, `503`, pânico):
   - `Content-Security-Policy` estrita por padrão, com `{nonce}` substituído por 128 bits do CSPRNG do sistema em hexadecimal, novos a cada requisição;
   - `X-Content-Type-Options: nosniff`, `Cross-Origin-Opener-Policy: same-origin` e `Referrer-Policy`;
   - `Strict-Transport-Security` fora de `development` e `test`.

   O que a action já definiu prevalece. O extrator `rors::CspNonce` entrega o nonce para `<script nonce>`. Se o sistema não fornecer aleatoriedade, a requisição recebe `500`: a resposta falha fechado, em vez de sair sem nonce.
4. **Validação no boot, antes dos ganchos** (nenhuma conexão é aberta com configuração insegura):
   - **`RORS-SEC-003`:** fora de `development` e `test`, `csrf.enabled = false`, `headers.enabled = false` ou `csp` vazio sem o motivo correspondente em `allow_insecure`. Com o motivo, a aplicação sobe e registra um aviso.
   - **Lista positiva de ambientes locais.** Ambientes que o framework não reconhece (`staging`, `prod`, `Production`, um erro de digitação) são tratados como produção, e a validação falha fechado.
   - **Motivo só em arquivo.** Um motivo em `allow_insecure` vindo de variável de ambiente é ignorado, com aviso. Ele precisa estar num arquivo de configuração versionado (ou no código, por `.set`), como manda o docs/17. É o mesmo princípio do `ai.permissions.default` (ADR 0009).
   - **`RORS-SEC-004`:** isenção sem `reason`, com path que não começa com `/` ou que é a raiz (`/`, o que isentaria a aplicação inteira), origem confiável que não é `http(s)://host[:porta]`, ou valor de cabeçalho inválido, como uma quebra de linha na CSP ou no HSTS. Essa validação vale em todos os ambientes, para falhar no CI e não no deploy.
5. **Posição na pilha:** depois do `trace` e antes do `timeout`. A recusa entra no span da requisição e leva o `x-request-id`, e as respostas de timeout e de pânico também recebem os cabeçalhos.
6. **Fora deste incremento:**
   - token sincronizado e cookies `__Host-` (camadas 3 e 4), que chegam com as sessões;
   - `#[csrf(skip, reason)]` na action, que hoje é feito pela configuração;
   - `RORS-SEC-001` (`rors check security`);
   - `/_rors/csp-report`, Trusted Types, `Permissions-Policy`, COEP e CORS.

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| Token sincronizado já agora | Exige sessão e cookie, que ainda não existem; o token protege só formulários que o incluem, enquanto a verificação de origem protege toda action sem mudança no código |
| Recusar requisições sem `Origin` nem `Sec-Fetch-Site` | Quebraria clientes HTTP, testes e integrações entre servidores, que não enviam esses cabeçalhos e não carregam credenciais do navegador |
| Aceitar `Sec-Fetch-Site: same-site` | Um subdomínio comprometido ou de terceiros (hospedagem de usuários) atacaria o domínio principal; quem precisa lista a origem em `trusted_origins` |
| Nonce em base64 com dependência nova | O hexadecimal é válido na gramática da CSP, e o `getrandom` já estava na árvore pelo `uuid` |
| Desligar proteções em produção só com aviso | O docs/17 exige motivo versionado; sem ele o boot falha |

## Consequências

- **Positivas:**
  - toda action que muda estado nasce protegida contra CSRF de navegador, sem código;
  - páginas HTML têm CSP estrita, e scripts inline precisam do nonce da requisição;
  - desligar uma proteção em produção deixa texto revisável no repositório.
- **Negativas e riscos:**
  - a CSP padrão bloqueia scripts e estilos inline sem nonce. Páginas que já usavam inline precisam do `CspNonce` ou de uma CSP própria em `security.headers.csp`;
  - o CSRF por origem depende de o navegador enviar `Sec-Fetch-Site` ou `Origin`. Navegadores muito antigos sem nenhum dos dois ficam sem a proteção até o token (camada 3);
  - atrás de um proxy que reescreve `Host`, a comparação com `Origin` falha. Nesse caso, ou o proxy preserva o `Host`, ou a origem pública entra em `trusted_origins`.
- **Migração e compatibilidade:**
  - `[security]` era seção reservada e aceitava qualquer chave. Agora chaves desconhecidas são erro (`RORS-CFG-001`);
  - um formulário ou `fetch` de outra origem que muda estado passa a receber `403`.
