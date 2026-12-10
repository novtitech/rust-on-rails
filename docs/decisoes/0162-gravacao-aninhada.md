# 0162. `create_nested`: o changeset de fora e os de dentro num passo só

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0158](0158-changeset-aninhado.md), [ADR 0089](0089-insert-all.md), [docs/04 §4.7](../04-camada-de-dados.md#47-relacionamentos)

## Contexto

O [ADR 0158](0158-changeset-aninhado.md) trouxe o changeset composto: o `#[changeset(nested)]` prepara e valida os changesets de dentro junto com o de fora. A gravação ficou explícita, em quatro passos: validar, criar o de fora numa transação, pôr a chave dele nos de dentro e chamar o `insert_all`. A docs/04 deixou a gravação num passo só como prevista. Os quatro passos se repetem em toda action com formulário composto, e esquecer a transação grava o de fora sem os de dentro.

## Decisão

1. **`#[changeset(nested(foreign_key = <campo>))]`** diz qual campo do changeset de dentro recebe o `id` do de fora. O campo é um `Id` do Record de fora: outro tipo não compila, com o erro no nome da chave. O `nested` sem parênteses continua valendo, só para preparar e validar.
2. **`Record::create_nested(changeset, exec)`** grava tudo:
   1. `prepare` e `validate` do conjunto, como no `create`;
   2. o de fora;
   3. a chave dele em cada changeset de dentro;
   4. os de dentro com o `insert_all`, campo a campo, na ordem da struct.

   Os de dentro não são preparados de novo.
3. **Transação:** no pool, o `create_nested` abre a própria e só confirma no fim. Numa transação do chamador (`&mut tx`), grava nela. Uma recusa do banco num changeset de dentro, como uma coluna única, desfaz o de fora também.
4. **Erros:** os de validação chegam como no `validate` (`posts.1.title`). Os do banco num changeset de dentro também entram sob o nome do campo (`pinned.title`).
5. **Devolve o Record de fora.** Os de dentro são lidos pelas associações (`author.posts()`).
6. **Na compilação:** o `#[derive(Changeset)]` só implementa o trait `WritesNested` quando todo campo `nested` declara a `foreign_key`. Sem ele, o `create_nested` não compila, e a mensagem diz o que declarar. Um campo de dentro nunca fica para trás sem aviso.
7. **Fora deste incremento:**
   - atualizar e apagar os de dentro (o `_destroy` do Rails);
   - changesets aninhados em mais de um nível gravados pelo `create_nested` (chegou no ADR 0273);
   - devolver os Records de dentro.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Gravar os de dentro no próprio `create` | Mudaria um método existente, e um `nested` sem chave seria ignorado em silêncio na gravação |
| Chave deduzida da associação `belongs_to` do Record de dentro | Não há como o derive do changeset ler os atributos do Record de outro tipo; a chave explícita fica visível no formulário |
| Devolver `(Record, Vec<..>)` por campo | O tipo de retorno mudaria com o número de campos `nested`; as associações já leem os de dentro |
| `nested` sem chave pulado no `create_nested` | O formulário pareceria gravado por inteiro sem estar |

## Consequências

- **Positivas:**
  - um formulário composto é gravado numa linha, sempre numa transação, com os erros no campo certo.
- **Negativas e riscos:**
  - os Records de dentro exigem outra consulta para serem lidos;
  - o campo da chave ainda existe no changeset de dentro e precisa de um valor ao montá-lo (por exemplo, `Id::new(0)`), que o `create_nested` sobrescreve.
- **Migração e compatibilidade:**
  - API nova (`Record::create_nested`, `WritesNested` e a opção `foreign_key` do `nested`); o `create` e o `nested` sem parênteses não mudam.
