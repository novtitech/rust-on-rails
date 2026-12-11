# 0324. A glibc do servidor no `preflight` do deploy

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/11](../11-deploy.md), [ADR 0238](0238-rors-build-target.md), [ADR 0239](0239-plataforma-no-deploy-onprem.md)

## Contexto

O `preflight` do `rors deploy onprem` confere se a arquitetura do servidor (`uname -m`) roda o binário do pacote, antes de enviá-lo (ADR 0239). Ele não conferia a libc. Um binário `*-linux-gnu` é ligado à glibc, e numa distribuição com musl (Alpine e outras) ele não sobe: o loader `ld-linux` não existe. O deploy enviava o pacote, conferia o SHA-256, rodava a migração com o binário novo, e só aí falhava, com um `not found` que não diz o motivo. O ADR 0239 deixou essa conferência de fora.

## Decisão

1. **Com um pacote ligado à glibc, o `preflight` roda `getconf GNU_LIBC_VERSION`,** que só responde com a glibc. Se o comando falha (o `getconf` do musl não conhece a variável, e sem `getconf` também falha), o host para antes do envio com:

   ```text
   o servidor não tem a glibc (Alpine e outras distribuições com musl), e o pacote precisa dela: use [onprem] target = "x86_64-unknown-linux-musl" em config/deploy.toml
   ```

   É a mesma regra da arquitetura: o host falha, o deploy não toca os seguintes e nada foi enviado.
2. **Um pacote é ligado à glibc quando:**
   - a plataforma do pacote tem `-linux-gnu` (`x86_64-unknown-linux-gnu`, `armv7-unknown-linux-gnueabihf`);
   - ou, sem `target`, a máquina do build é Linux com glibc. A regra usa a plataforma com que o próprio `rors` foi compilado, que na prática é a mesma do `cargo build` da máquina.

   Um pacote musl (estático) ou de outro sistema não confere nada, nem o `--rollback`, que não envia pacote.
3. **A sugestão é a plataforma musl equivalente:** a do pacote com `-linux-gnu` trocado por `-linux-musl` (`gnueabihf` vira `musleabihf`), ou `<arquitetura>-unknown-linux-musl` sem `target`. O valor vem do `[onprem] target` já conferido (ADR 0238) ou da arquitetura local, e não de entrada livre.
4. **Fora deste incremento:**
   - a versão mínima da glibc: um binário compilado numa glibc mais nova que a do servidor também não sobe, mas a versão da máquina do build não está no `build-manifest.json`;
   - uma plataforma por host.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| `ldd --version` | A saída muda entre a glibc e o musl e vai para o stderr no musl; o `getconf GNU_LIBC_VERSION` dá a resposta pelo código de saída |
| Procurar o loader (`/lib64/ld-linux-x86-64.so.2`) | O caminho muda com a arquitetura e a distribuição |
| Rodar o binário enviado com `--version` | Só depois do envio; o objetivo é parar antes |

## Consequências

- **Positivas:**
  - um servidor Alpine com um pacote `gnu` para no `preflight`, com a plataforma que resolve.
- **Negativas:**
  - um servidor com glibc mas sem o `getconf` é recusado, e a mensagem diz, errado, que falta a glibc. O caso é incomum: o `getconf` vem no pacote da própria glibc (`libc-bin` no Debian, `glibc-common` no Fedora).

## Verificação

- **Teste unitário** (`rors-cli/src/onprem.rs`): `a_glibc_package_needs_a_server_with_glibc` confere:
  - a plataforma musl sugerida para `aarch64-unknown-linux-gnu`, `armv7-unknown-linux-gnueabihf` e a máquina local;
  - nenhuma conferência para musl e FreeBSD;
  - num servidor sem glibc, o deploy parado no `preflight`, sem envio e sem tocar o segundo host;
  - o comando no script;
  - nenhum `getconf` com um pacote musl.
- **O trecho do `preflight` num shell de verdade:**
  - nesta máquina (`glibc 2.43`), ele seguiu;
  - com um `getconf` que falha como o do musl (`getconf: GNU_LIBC_VERSION: unknown variable`, código 1) à frente no `PATH`, ele saiu com código 3 e a mensagem acima.

  Não houve um servidor Alpine de verdade nesta verificação.
- **Provas de falha:** o teste quebra com cada defeito injetado:
  - o script sem a conferência;
  - nenhuma plataforma conferida;
  - a sugestão sem trocar `gnu` por `musl`;
  - um pacote musl também conferido.
