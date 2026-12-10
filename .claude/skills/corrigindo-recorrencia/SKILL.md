---
name: corrigindo-recorrencia
description: Torna impossível repetir um erro que agentes ou pessoas cometem de novo no Rust on Rails, corrigindo no nível mais alto que funciona (arquitetura, tipo, lint ou teste cuja mensagem diz o que fazer) e deixando texto só para julgamento. Use quando o mantenedor corrigir o mesmo tipo de erro pela segunda vez, quando uma regra de .claude/rules for ignorada de novo ou quando pedirem para auditar regras que só existem em texto.
argument-hint: "[erro corrigido | arquivo de regra]"
---

# Corrigindo recorrência

Adaptada das skills `correct` e `no-prose` do [pstack](https://github.com/cursor/plugins/tree/main/pstack) (MIT, Lauren Tan; aviso em [`referencias/LICENCA-pstack.txt`](../../referencias/LICENCA-pstack.txt)).

Parta do pior caso: o próximo colaborador é um agente que só vê os arquivos que abriu, copia o exemplo mais próximo e segue o caminho mais curto que compila. Uma regra em texto não impede nada; uma checagem que falha, sim. Quando um erro se repete, o problema é a falta da checagem, não o texto da regra.

## 1. Nomeie a classe e junte a evidência

- Descreva a classe de erro numa frase ("chave de configuração nova sem entrada em `KEY_DOCS`").
- Junte pelo menos **duas** ocorrências reais: commits e reverts (`git log -S '<trecho>'`, `git log --grep`), comentários de revisão (`gh pr view <n> --comments`), correções do mantenedor nesta sessão. Com uma ocorrência só, registre no relatório e pare: checagem tem custo de manutenção.
- Veja na tabela "Regras e o que as impõe" de [`.claude/README.md`](../../README.md) se a regra já é imposta. Procure a checagem pelo **comportamento**, não só pelo nome do símbolo: o teste que garante `KEY_DOCS` chama `Config::explain` e não aparece num `grep KEY_DOCS`. Se a checagem existe e o erro passou mesmo assim, o problema é a checagem (furada ou contornada): conserte-a.

## 2. Corrija no nível mais alto que funciona

1. **Arquitetura:** um único dono para cada estado e um único jeito suportado. Esconda o que é interno (`pub(crate)`, `__private`) para o uso errado não compilar; troque listas sincronizadas à mão por uma fonte só; apague o jeito antigo que um agente copiaria.
2. **Tipos:** `enum` e newtype que tornam o estado inválido impossível de escrever; código gerado que confere na compilação, como as colunas tipadas do `#[derive(Record)]` no lugar de nomes de coluna em string.
3. **Lint ou teste de contrato com mensagem que diz o conserto:** lint em `[workspace.lints]` no `Cargo.toml`, teste de contrato no crate dono (como `every_framework_key_is_documented`), etapa de CI. A mensagem de erro nomeia o arquivo, o tipo ou a função certa. Se o padrão errado já é comum, corrija tudo no mesmo PR ou faça a checagem falhar só no que a mudança acrescenta.
4. **Teste de comportamento** em `examples/hello/tests/` ou no módulo.
5. **Texto** em `.claude/rules/` ou numa skill, só para o que exige julgamento, com um exemplo do erro.

Explique por que o nível acima não serviu. Lint novo vale para todo o workspace: rode `cargo clippy --workspace --all-targets -- -D warnings`. Dependência nova segue `.claude/rules/dependencias.md`.

## 3. Prove que a checagem falha

- Reintroduza o erro real numa worktree temporária (`git worktree add --detach <dir> <commit-com-o-erro>`, ou reaplique o trecho) e mostre a checagem falhando com a mensagem que diz o conserto. Checagem que nunca falhou não prova nada.
- Mostre que ela passa na árvore corrigida, com o mesmo comando que o CI roda.
- Exceção legítima fica no próprio lugar, com `#[expect(<lint>, reason = "…")]`: o `expect` acusa quando a exceção deixar de ser necessária. A aprovação humana acontece no PR.

## 4. Tire o texto que ficou redundante

- Na rule, reduza o que a checagem passou a impor a uma linha que aponta para ela (o porquê pode ficar). Nunca apague regra de segurança ou operacional antes de a checagem existir e passar.
- Atualize a linha da regra na tabela de `.claude/README.md` e, se for o caso, a coluna **Imposto por** de [`.claude/referencias/contratos.md`](../../referencias/contratos.md).
- O `AGENTS.md` é carregado em toda sessão: lá fica só o que vale sempre.

## 5. Entregue

Um commit por classe, em Conventional Commits. Rode a skill `verificando-pronto`. Mudanças em `.claude/`, `Cargo.toml` (lints) e `.github/` passam por CODEOWNERS.

```markdown
| Classe | Ocorrências (evidência) | Nível escolhido | Por que não um nível acima | Prova de que falha |
|--------|-------------------------|-----------------|----------------------------|--------------------|
```

**Registradas sem checagem:** <classes com uma ocorrência só>
