# 0207. *Sticky reads*: leituras no primário depois de uma escrita

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0157](0157-replica-de-leitura.md), [docs/03 §3.8](../03-arquitetura-interna.md), [docs/04](../04-camada-de-dados.md)

## Contexto

Com a réplica de leitura (ADR 0157), a action escolhe `ctx.db().reader()` para o que tolera atraso. O caso mais comum quebra justamente aí: o cliente cria um registro (`POST`), é levado à página dele (`GET`), e a página lê da réplica, que ainda não recebeu a escrita. O resultado é `404` ou um dado velho logo depois de salvar. A ADR 0157 deixou os *sticky reads* planejados, porque exigem saber, por requisição, se houve escrita e por quanto tempo esperar a réplica.

## Decisão

1. **Escopo por task no `rors-core`** (`read_routing::on_primary`): dentro dele, o `Db::reader()` devolve o primário. O `rors-record` só consulta o escopo, sem conhecer HTTP.
2. **Numa requisição de escrita** (método que não é `GET`, `HEAD` nem `OPTIONS`), a action e a sessão rodam no escopo. Uma action de comando que lê pelo `reader()` lê o que acabou de gravar.
3. **Depois da escrita, o cookie `__Host-rors_primary`** (`Secure`, `HttpOnly`, `SameSite=Lax`, pelo `Cookie` da ADR 0173) guarda o instante, em segundos, até o qual as leituras do mesmo cliente continuam no primário. O `Max-Age` é o mesmo prazo. Uma requisição com o cookie dentro do prazo também roda no escopo.
4. **`database.sticky_reads`**, uma duração:
   - padrão `5s`, até `5m`;
   - `0s` desliga;
   - abaixo de 1 s vale 1 s.

   A camada só existe com `database.reader_url`: sem réplica, nada muda, nem o cookie.
5. **O cliente não estende o próprio prazo:** um cookie com instante além de `agora + sticky_reads` é ignorado. O cookie só desvia as leituras daquele cliente, e nunca por mais que o configurado.
6. **Limites conhecidos, documentados:**
   - um cliente sem cookies (uma integração de API) só tem a aderência dentro da própria requisição de escrita;
   - tasks criadas com `tokio::spawn` ficam fora do escopo.

## Alternativas consideradas

- **Guardar a última escrita na sessão:** daria o mesmo resultado para quem tem sessão, mas obrigaria a gravar a sessão a cada escrita e não valeria para quem não a usa. O cookie próprio é independente e não toca o armazenamento.
- **Medir o atraso real da réplica (LSN do PostgreSQL):** é exato, mas depende do banco, custa uma consulta por leitura e não existe no SQLite. O prazo configurado cobre o atraso típico, e o operador o ajusta ao que mede.
- **Roteamento automático (toda leitura na réplica, sem o `reader()`):** continua planejado. A escolha explícita da ADR 0157 é mantida, e os *sticky reads* valem para ela.

## Consequências

- "Criar e mostrar" funciona com réplica sem mudar o código da action: a página de detalhe pode ler pelo `reader()`.
- Por alguns segundos depois de cada escrita, as leituras do cliente que escreveu voltam ao primário. A carga desvia só para quem acabou de escrever.
- Nova chave `database.sticky_reads` e novo módulo público `rors_core::read_routing`.
