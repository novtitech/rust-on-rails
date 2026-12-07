# 0066. E-commerce de referência em `examples/ecommerce`

- **Status:** Proposta
- **Data:** 2026-12-07
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/13 §13.3](../13-roadmap.md), [docs/14](../14-ia-nativa.md), [ADR 0061](0061-rors-bench-de-produtividade.md)

## Contexto

O primeiro critério de saída do MVP (docs/13 §13.3) é um "e-commerce de referência em produção, escrito majoritariamente por agentes usando apenas as ferramentas do framework". O `examples/hello` é o contrato de comportamento do framework, mas é feito à mão e não exercita o fluxo de um produto: cadastro, catálogo, carrinho, pedido, estoque, e-mail e área administrativa.

Construir o e-commerce com o `rors new` e os geradores mostra onde as ferramentas faltam ou geram código que precisa de conserto. Cada lacuna encontrada vira correção no framework ou fica registrada aqui.

## Decisão

1. **Lugar:** `examples/ecommerce`, criado com `rors new ecommerce --path examples/ecommerce --rors-path ../../crates/rors --db postgres`.
   - Entra no workspace do repositório, para que o `cargo test --workspace` rode os testes dele. Por isso, a linha `[workspace]` gerada sai.
   - Nenhuma outra edição no que o `rors new` gerou.
   - Os testes usam SQLite em memória, como em todo projeto gerado com `--db postgres`.
2. **Feito por agente, com as ferramentas do framework.** Cada parte nasce de um gerador (`rors g auth`, `scaffold`, `model`, `migration`, `job`, `mailer`, `systemd`, `dockerfile`) e é completada à mão só onde o gerador não chega. O que o gerador não cobre entra na lista de lacunas, abaixo.
3. **Escopo funcional:**

   | Fatia | Conteúdo |
   |-------|----------|
   | `accounts` | Cadastro, login e logout (`rors g auth`) e o papel de administrador |
   | `catalog` | Categorias e produtos (preço em centavos, estoque, ativo). Vitrine pública e CRUD só para administradores |
   | `cart` | Carrinho do usuário logado: incluir, alterar a quantidade e remover |
   | `orders` | Checkout numa transação: confere e baixa o estoque, grava o pedido com os preços do momento, esvazia o carrinho e enfileira o e-mail de confirmação. Pedidos do próprio usuário |

4. **Critério de pronto do exemplo:**
   - testes de integração do fluxo inteiro (cadastro, carrinho, checkout, estoque insuficiente, pedido de outro usuário, área administrativa sem permissão);
   - `rors verify` verde no projeto;
   - `rors check authz` sem action sem política;
   - unidades systemd e Dockerfile gerados.
5. **"Em produção" fica para quem tem a infraestrutura.** Pôr o exemplo num servidor público exige domínio, host e banco, que são decisão de quem mantém o projeto. O exemplo traz tudo para o `rors deploy onprem`, mas o deploy não faz parte deste incremento.

## Estado

| Parte | Situação |
|-------|----------|
| Projeto (`rors new`), contas (`rors g auth`) e papel de administrador (`rors g migration AddAdminToUsers`) | Feito |
| Catálogo (`rors g scaffold Category` e `Product --in catalog`), escrita só para administradores, vitrine pública | Feito, com teste de acesso (`401` sem login, `403` para cliente, `201` para administrador) |
| Carrinho, checkout com estoque e e-mail de confirmação | Próximo |
| Unidades systemd e Dockerfile | Próximo |

## Lacunas encontradas

| # | Lacuna | Destino |
|---|--------|---------|
| 1 | `rors g migration AddAdminToUsers admin:boolean` cria a coluna, mas não acrescenta o campo ao Record `User`. O campo foi escrito à mão | A decidir: o gerador pode acrescentar o campo ao Record da tabela quando o encontrar |
| 2 | O `TestApp` não guardava cookies. O `rors g auth` gera um `Browser` próprio em `tests/accounts.rs`, e cada arquivo de teste que exige login teria de copiá-lo | Corrigido no framework: `TestApp::client()`. Falta o template do `rors g auth` usá-lo |
| 3 | Num projeto com `rors g auth`, o `scaffold` ainda gera a policy de desenvolvimento local (`manage_x(ctx)`) e testes que escrevem sem login. Foi preciso reescrever a policy para receber o `User` e fazer os testes logarem como administrador | A decidir: o `scaffold` pode detectar a fatia `accounts` e gerar a policy com `current_user` |
| 4 | O corpo JSON é lido pelo extrator antes do `authorize!`. Um cliente sem permissão que manda um corpo incompleto recebe `422`, com o nome do campo que falta, e não `403` | A decidir: autorizar antes de ler o corpo exige outra forma de declarar a policy na action |
| 5 | O `config/development.toml` gerado recomenda `RORS__DATABASE__URL` para um banco com senha. A variável também vale nos testes: com ela no shell, o `rors verify` rodou os testes contra o banco de desenvolvimento, sem isolamento, e eles falharam por e-mails repetidos | A decidir: uma variável só do ambiente (`development`), ou o `rors test` e o `rors verify` avisarem |

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| Projeto fora do workspace, como um usuário teria | O `cargo test --workspace` não rodaria os testes, e uma mudança no framework que quebra o exemplo passaria pelo CI |
| Estender o `examples/hello` | O `hello` é o contrato de comportamento, escrito à mão. O e-commerce mede as ferramentas de geração |
| Escrever o e-commerce à mão | Não provaria a tese: o objetivo é ver o que os geradores e os agentes produzem |

## Consequências

- **Positivas:**
  - as ferramentas de geração ganham um teste de ponta a ponta realista;
  - as lacunas viram uma lista concreta de correções.
- **Negativas e riscos:**
  - o build do workspace fica mais lento com mais um crate;
  - uma mudança num template não muda o exemplo sozinha: ele mostra o código de quando foi gerado.
- **Migração e compatibilidade:** nada muda para quem usa o framework.
