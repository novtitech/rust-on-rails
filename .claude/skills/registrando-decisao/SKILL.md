---
name: registrando-decisao
description: Registra uma decisão de arquitetura ou de design do Rust on Rails como ADR numerado em docs/decisoes, com contexto, alternativas e consequências. Use quando uma mudança altera API pública, convenções, configuração, dependências estruturais ou a filosofia do framework, ou quando o usuário pedir para documentar uma decisão.
argument-hint: "<título da decisão>"
---

# Registrando decisão (ADR)

1. Liste `docs/decisoes/` e use o próximo número livre com 4 dígitos (`0001`, `0002`…).
2. Crie `docs/decisoes/NNNN-titulo-em-kebab-case.md` a partir de [modelo.md](../../../docs/decisoes/modelo.md).
3. Preencha com fatos do código e das discussões; marque como **Proposta** até um mantenedor aprovar no PR.
4. Se a decisão substitui outra, atualize o status da antiga para "Substituída por NNNN" (nunca apague ADRs).
5. Atualize o documento de `docs/` afetado e adicione a linha no índice `docs/decisoes/README.md`.

Uma ADR responde a: qual problema, quais forças, o que decidimos, o que rejeitamos e por quê, e o que fica mais fácil ou mais difícil depois. Uma página no máximo.
