# 0019. Sessões no banco: `DbSessionStore` e `security.session.store` (M4.8)

- **Status:** Proposta
- **Data:** 2026-12-07
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0018](0018-sessoes-e-token-csrf.md), [docs/09 §9.7](../09-seguranca.md), [docs/17](../17-configuracao-e-modularidade.md), [ADR 0003](0003-fundacao-da-camada-de-dados.md)

## Contexto

O ADR 0018 trouxe as sessões com o armazenamento em memória. Esse armazenamento perde as sessões ao reiniciar e não serve para mais de uma instância. O docs/09 diz que a sessão fica numa tabela, o que permite listar dispositivos, revogar e invalidar todas depois da troca de senha. O docs/17 põe `auth` (sessões) sobre `web` e `record`.

## Decisão

1. **`rors::auth::DbSessionStore`** implementa `SessionStore` sobre o `Db` da aplicação. Ele fica no crate `rors-auth`, atrás da feature `database`, que o `rors` liga junto com `sqlite` ou `postgres`. O `rors-record` continua sem depender da camada web.
2. **Tabela `rors_sessions`**, criada por uma migration da aplicação com o helper `rors::auth::create_sessions_table(m)`:
   - colunas: `id`, `token_hash` (único: o SHA-256 do token, nunca o token), `subject` (texto, nulo para anônimos; `text` porque o `VARCHAR(255)` de `string` no PostgreSQL não cabe os 256 bytes aceitos), `data` (os valores em JSON), `created_at` e `last_seen_at` (segundos desde 1970);
   - índices em `subject` (para `revoke_subject`), `last_seen_at` e `created_at` (para a limpeza).

   A tabela fica na migration da aplicação, e não numa migration do framework, para que só exista em quem a usa e apareça no `db/schema.rs` e no histórico do projeto.
3. **Consultas** fixas, com parâmetros, nos dois dialetos:
   - `update` é um `UPDATE … WHERE token_hash = ?` e devolve se alguma linha mudou. Assim, uma sessão apagada não volta (ADR 0018);
   - `delete_subject` apaga por `subject`.
4. **Expiradas:** na primeira sessão criada depois do boot e depois a cada 100, uma tarefa em segundo plano apaga as que passaram de `idle_timeout` ou `max_age`, com dois `DELETE`, cada um sobre uma coluna indexada (um `OR` varreria a tabela). O login não espera a limpeza, e uma falha nela só gera aviso. `purge_expired()` também é pública, para um job periódico. `DbSessionStore::new` deve receber os prazos da configuração (o `.database()` faz isso); um prazo zero desliga a limpeza. A conferência de expiração no carregamento (ADR 0018) continua valendo, então uma linha velha nunca é aceita.
5. **Escolha:**
   - `security.session.store = "memory"` (padrão) ou `"database"`;
   - com `database`, o `.database()` registra o `DbSessionStore`;
   - sem `.database()`, o boot falha (`RORS-SEC-004`), em vez de voltar à memória em silêncio;
   - um `dyn SessionStore` registrado com `.provide(..)` sempre tem precedência;
   - outro valor de `store` é erro, mesmo com um armazenamento registrado;
   - com `database` e outro armazenamento registrado, o boot registra um aviso;
   - sem a tabela, o app sobe, mas as requisições que usam sessão respondem `503 RORS-AUTH-005` sem detalhes; o log sugere `rors db migrate`.
6. **Dados ilegíveis** em `data` (gravados à mão ou por outra versão) invalidam a sessão inteira, com aviso no log: um valor perdido pode ser estado de segurança (ex.: MFA pendente), então a falha é fechada.
7. `SessionData` ganha `Default`, para que armazenamentos de fora do framework montem a sessão a partir das colunas.

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| Migration do framework aplicada automaticamente | Criaria a tabela em toda aplicação com banco, use ela sessões ou não, e fora do histórico do projeto |
| `DbSessionStore` no `rors-record` | Faria a camada de dados depender da web; o docs/17 põe as sessões no `auth` |
| Token como chave primária | O DSL de migrations cria `id` inteiro; `token_hash` único dá o mesmo acesso indexado |
| Limpeza em toda criação | Um `DELETE` por login; a cada 100 dilui o custo e a conferência na leitura garante a expiração |
| Limpeza dentro da requisição | O login esperaria a varredura, e no SQLite (um escritor) as outras escritas também |
| Dados ilegíveis como sessão sem valores | Manteria o login e perderia estado de segurança em silêncio |
| Voltar à memória quando falta `.database()` | Falharia aberto: sessões perdidas e não compartilhadas sem aviso |

## Consequências

- **Positivas:**
  - as sessões sobrevivem a reinícios e são compartilhadas entre instâncias;
  - `revoke_subject` vale para todas as instâncias;
  - o banco não guarda tokens utilizáveis.
- **Negativas e riscos:**
  - cada requisição com sessão faz uma leitura no banco, e uma escrita no máximo por minuto, ou quando a action grava;
  - a tabela cresce entre as limpezas.
- **Migração e compatibilidade:**
  - o padrão continua `memory`;
  - para usar o banco, crie a migration com `create_sessions_table`, rode `rors db migrate` e defina `security.session.store = "database"`.
