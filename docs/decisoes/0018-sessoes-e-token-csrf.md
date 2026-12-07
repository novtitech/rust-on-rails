# 0018. Sessões de navegador e token sincronizado contra CSRF (M4.7)

- **Status:** Proposta
- **Data:** 2026-12-07
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/09 §9.3 e §9.7](../09-seguranca.md), [ADR 0012](0012-protecoes-http-padrao.md), [ADR 0014](0014-senhas-argon2id.md), [ADR 0015](0015-bridge-servidor.md), [docs/17](../17-configuracao-e-modularidade.md)

## Contexto

O framework já tem senhas (ADR 0014), mas não tem como lembrar quem fez login. O docs/09 define:

- sessões opacas (token aleatório, revogável, guardado em cookie `__Host-`), preferidas a JWT no navegador;
- as camadas 3 (token sincronizado, mascarado contra BREACH, enviado pelo Bridge num cabeçalho) e 4 (cookies `SameSite`, `Secure`, `HttpOnly`, `__Host-`) da proteção contra CSRF. As camadas 1 e 2 (Fetch Metadata e `Origin`) existem desde o ADR 0012.

O cliente `@inertiajs/react` usa o axios, que lê o cookie `XSRF-TOKEN` e o devolve no cabeçalho `X-XSRF-TOKEN` sem configuração.

## Decisão

1. **`rors::Session`**, extrator das actions:
   - `subject()`, `is_authenticated()`, `get`, `insert` e `remove` para valores pequenos;
   - `login(subject)` e `logout()`;
   - `revoke_subject(subject)`, que encerra todas as sessões de alguém (ex.: depois de trocar a senha).
2. **Token opaco, guardado como hash:**
   - o cookie `security.session.cookie_name` (padrão `__Host-rors_session`) leva 256 bits aleatórios do CSPRNG do sistema, em hexadecimal;
   - o armazenamento conhece só o SHA-256 do token, então quem lê o armazenamento não consegue montar um cookie válido;
   - o cookie leva `HttpOnly`, `Secure`, `SameSite=Lax` (ou `Strict`), `Path=/`, nenhum `Domain` e `Max-Age = max_age`.
3. **Ciclo de vida:**
   - a sessão nasce quando a action grava algo (`insert` ou `login`). Visitante que só navega não ocupa o armazenamento;
   - `login` troca o token e o segredo do CSRF (contra fixação de sessão) e reinicia `max_age`. Os valores continuam;
   - expira por inatividade (`idle_timeout`, padrão `12h`) ou por idade (`max_age`, padrão `7d`). A sessão expirada é apagada, e o cookie também;
   - o último uso é gravado no máximo uma vez por minuto;
   - `logout` apaga a sessão, expira o cookie e troca o segredo do CSRF. Se a action gravar algo depois (uma mensagem "você saiu"), nasce uma sessão anônima com **outro** token;
   - as mudanças são gravadas mesmo quando a action devolve erro ou entra em pânico: um `login` feito antes de uma falha continua valendo.
4. **Armazenamento:**
   - a trait `rors::session::SessionStore` tem `load`, `create`, `update`, `delete` e `delete_subject`. `update` só grava uma sessão que ainda existe: uma requisição lenta que carregou a sessão antes de um `logout` ou `revoke_subject` não a traz de volta, e o cookie dela expira;
   - o padrão é `MemoryStore`, limitado a `max_memory_sessions` (padrão 50 000, até ~200 MB de valores no pior caso). Cheio, ele descarta as expiradas e depois um décimo das restantes, primeiro as anônimas e as usadas há mais tempo. Assim, uma enxurrada de visitantes anônimos não derruba quem fez login;
   - outro armazenamento entra com `.provide::<dyn SessionStore>(..)`. O armazenamento no banco é o próximo incremento;
   - erro do armazenamento vira `503 RORS-AUTH-005`, sem detalhes na resposta. A requisição falha fechada.
5. **Limites:**
   - `subject` tem de 1 a 256 bytes, e os valores somam até 4 KiB de JSON (`RORS-AUTH-007`);
   - um `insert` recusado não muda nada.
6. **Token contra CSRF (camada 3), sem estado no servidor:**
   - O segredo (32 bytes) fica no cookie `HttpOnly` `security.csrf.secret_cookie_name` (padrão `__Host-rors_csrf`), criado na primeira página.
   - Cada página leva no cookie legível `security.csrf.cookie_name` (padrão `XSRF-TOKEN`) a cópia `máscara || máscara XOR segredo`, com máscara nova a cada página, contra BREACH. O axios do Inertia a devolve em `X-XSRF-TOKEN`; `X-CSRF-Token` também é aceito.
   - "Página" é uma resposta `text/html` ou com `X-Inertia`. Respostas JSON não ganham cookies, e APIs continuam sem estado.
   - `POST`, `PUT`, `PATCH` e `DELETE` que trazem o cookie da sessão ou o do segredo precisam do token, comparado em tempo constante. Sem ele, `403 RORS-SEC-007`.
   - Sem esses cookies não há credencial ambiente para um ataque usar, e as camadas 1 e 2 continuam valendo.
   - Os paths de `security.csrf.skip` são isentos. O token está ligado por padrão (`security.csrf.token`), e desligá-lo fora de `development` e `test` exige `security.allow_insecure.csrf`.
   - O prefixo `__Host-` impede que um subdomínio plante o segredo (*cookie tossing*). Por isso o segredo pode ficar num cookie, sem estado no servidor.
7. **Cookies (camada 4):**
   - `security.session.secure = false` só é aceito em `development` e `test`, e aí os nomes não podem usar `__Host-` nem `__Secure-`;
   - `same_site = "none"` é recusado;
   - erros de configuração impedem o boot (`RORS-SEC-004`).
8. **Cache:** uma resposta que grava o cookie da sessão ou o segredo do CSRF leva `Cache-Control: no-store`, para que um CDN ou proxy nunca entregue esses cookies a outra pessoa. Uma resposta a uma requisição com sessão leva `Vary: Cookie`. O token mascarado sozinho não exige isso, porque não serve sem o segredo.
9. **Posição na pilha:** a camada de sessão fica por dentro do prazo (`web.timeout`), para que um armazenamento lento seja cortado, e por fora do `CatchPanic`, para gravar mesmo depois de um pânico virar `500`. As camadas 1 e 2 e o limite de requisições rodam antes.
10. **Testes:** `TestResponse::cookie(nome)` lê o `Set-Cookie`.
11. **Fora deste incremento:**
    - o armazenamento no banco e a tabela de sessões;
    - `rors g auth`;
    - `Current<User>` e a camada `Authenticate`;
    - o cookie criptografado (AEAD) como armazenamento sem estado;
    - `RORS-SEC-001`;
    - formulários HTML com o token embutido.

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| Cookie criptografado com os dados (estilo Rails) | Exige gerenciar a chave e não permite revogar uma sessão; o docs/09 pede sessões revogáveis. Fica como opção futura |
| Guardar o token em texto no armazenamento | Um vazamento do banco daria sessões válidas; o hash custa um SHA-256 por requisição |
| Token do CSRF guardado na sessão | Obrigaria a criar uma sessão para cada visitante que abre um formulário (login, cadastro); o segredo em cookie `__Host-` dá a mesma garantia sem estado |
| Double-submit simples (cookie igual ao cabeçalho) | Vulnerável a *cookie tossing* sem o prefixo `__Host-` e a BREACH sem máscara |
| JWT no cookie | Não é revogável e não cabe com assinaturas pós-quânticas (docs/09 §9.9) |
| Cabeçalho `X-CSRF-Token` com meta tag | O axios do Inertia já lê o cookie `XSRF-TOKEN`; a meta tag exigiria código no cliente |

## Consequências

- **Positivas:**
  - login, logout e revogação seguros por padrão, com fixação de sessão e CSRF tratados pelo framework;
  - o Inertia funciona sem configuração no cliente;
  - APIs com JSON e `Bearer` não mudam.
- **Negativas e riscos:**
  - o armazenamento em memória perde as sessões ao reiniciar e não serve para mais de uma instância; o armazenamento no banco resolve isso;
  - o Safari não aceita cookies `Secure` em `http://localhost`. Nesse caso, use `secure = false` com nomes sem `__Host-` em `config/development.toml`;
  - requisições simultâneas na mesma sessão gravam em ordem de chegada: a última gravação vence, mas nenhuma recria uma sessão apagada;
  - páginas que gravam o segredo do CSRF ou a sessão não entram em cache (`no-store`);
  - visitantes anônimos ainda podem criar sessões em actions que gravam para eles; o limite de requisições e o descarte das anônimas primeiro reduzem o efeito.
- **Migração e compatibilidade:**
  - aplicações que não usam `Session` não mudam, exceto num caso: páginas HTML passam a enviar os dois cookies de CSRF;
  - clientes que enviam `POST` com esses cookies precisam mandar o token. O Inertia já faz isso, e formulários HTML puros, ainda não suportados, precisarão do campo;
  - as chaves novas de `[security.session]` e `[security.csrf]` têm padrão.
