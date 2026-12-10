# 0263. Flash nas escritas do scaffold

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0042](0042-generate-scaffold.md), [ADR 0261](0261-flash.md), [ADR 0262](0262-layout-com-flash-no-projeto.md)

## Contexto

O `rors g scaffold` gera o CRUD inteiro pelo Bridge. O formulário envia JSON pelo `useForm` e, depois do sucesso, navega para outra página (`show` depois de criar, `index` depois de apagar). Com o flash (ADR 0261) e o `AppLayout` que o mostra (ADR 0262), faltava a confirmação "salvo" que todo CRUD tem. Sem ela, o usuário só percebe o sucesso pela troca de página.

## Decisão

1. **O `create`, o `update` e o `delete` do scaffold recebem o extrator `Flash`** e gravam, depois da escrita e antes da resposta:
   - `"Registro criado."` no `create`;
   - `"Registro atualizado."` no `update`;
   - `"Registro apagado."` no `delete`.

   O mesmo vale para o scaffold com `--owner`.
2. **A resposta não muda:** `201` com `Location`, `200` com o JSON e `204`. A mensagem vai para a sessão e aparece na página que o formulário visita em seguida, uma vez só.
3. **As páginas (`index`, `new`, `show`, `edit`) não gravam nada,** e a API JSON (`rors g api`) também não. Um cliente de API não tem página seguinte, e a mensagem ficaria na sessão.
4. **Texto neutro em português,** sem o nome do Record. "Produto criado." pediria concordância de gênero que o gerador não sabe fazer. O texto está na action, e o projeto o troca por `t!(..)` quando quiser.
5. **Uma falha ao gravar o flash** (a sessão passaria de 4 KiB, `RORS-AUTH-007`) vira a resposta de erro, como qualquer `?` da action. A escrita no banco já aconteceu: a mensagem é pequena e cabe com folga no limite.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Mensagens no `.ftl` com `t!(locale, ..)` | Mais três chaves e o extrator `Locale` em cada action para um texto que o projeto vai reescrever; fica a cargo do projeto, que já tem o I18n pronto |
| Ignorar o erro do flash (`let _ =`) para não falhar depois da escrita | Esconde uma sessão cheia; o limite é alto o bastante para três frases curtas |
| Gravar o flash também na API do `rors g api` | Sem página seguinte, a mensagem ficaria na sessão até a próxima página, fora de contexto |

## Consequências

- **Positivas:** o CRUD gerado confirma cada escrita no layout, sem código a mais no frontend.
- **Negativas:**
  - Um `POST` anônimo em `development` cria uma sessão só para guardar a mensagem.
  - Num projeto criado antes do ADR 0262, sem `SharedProps`, a mensagem fica na sessão sem ser lida, até o projeto registrar as props compartilhadas. Cada escrita troca a anterior, então ela não acumula.
- **Fora deste incremento:** o `rors g auth` gravar flash no login, no logout e na troca de senha (chegou no ADR 0268).

## Verificação

- **Testes em `rors-cli/src/data/tests.rs`:** o helper `assert_write_actions_flash` confere, no scaffold comum e no com `--owner`:
  - que o `create`, o `update` e o `delete` recebem `flash: Flash` e gravam a mensagem antes do `Ok(..)`;
  - que o `index` e o `show` não tocam no flash.
- **Provas de falha:** cada teste falha sem a linha do `create` (scaffold comum) ou do `delete` (`--owner`).
- **Projeto gerado:** `rors new --preset fullstack`, `rors g scaffold Product name:string`, `rors db migrate`, `rors contracts` e `rors verify` terminaram com `✔ verify passou`. O único aviso é o de sempre do scaffold, a policy ainda sem regra.
- **Fluxo real:** um teste acrescentado no projeto gerado faz, com o token contra CSRF como o navegador, `POST`, `GET`, `GET`, `PATCH`, `GET`, `DELETE`, `GET`, `GET` em `/products`. Os `GET` mostraram em `props.shared`:
  ```text
  GET /products: {"flash":{"notice":"Registro criado."}}
  GET /products: {"flash":{}}
  GET /products: {"flash":{"notice":"Registro atualizado."}}
  GET /products: {"flash":{"notice":"Registro apagado."}}
  GET /products: {"flash":{}}
  ```
