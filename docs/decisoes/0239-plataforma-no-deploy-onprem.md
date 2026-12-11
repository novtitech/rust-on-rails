# 0239. Plataforma do binário no `rors deploy onprem`

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0033](0033-deploy-onprem.md), [ADR 0238](0238-rors-build-target.md), [docs/11 §11.4](../11-deploy.md#114-suporte-nativo-por-alvo)

## Contexto

O `rors build --target` (ADR 0238) gera o pacote para outra plataforma, mas o `rors deploy onprem` ainda constrói para a plataforma local. Isso deixa dois problemas:

- Quem faz o deploy de um notebook x86_64 para um servidor ARM não tem como pedir o build certo.
- Nada confere se o servidor roda o binário do pacote. Um pacote da arquitetura errada passa pelo envio e pela conferência dos SHA-256, troca o link `current` e só então falha. O `/ready` não responde, e o deploy volta, depois de já ter parado o serviço.

## Decisão

1. **`[onprem] target = "<plataforma>"`** em `config/deploy.toml` faz o build do deploy usar `rors build --target`. A plataforma passa pela mesma conferência do ADR 0238. Sem a chave, nada muda: o build é para a plataforma local.
2. **O `--skip-build` confere o pacote.** O `target` do `build-manifest.json` precisa ser o de `[onprem] target`, os dois ausentes ou os dois iguais. Se forem diferentes, o comando para antes de conectar e diz qual `rors build` rodar.
3. **O `preflight` confere a arquitetura do servidor**, antes de qualquer envio:
   - o `uname -m` precisa estar entre os nomes que rodam o binário (`x86_64` ou `amd64`, `aarch64` ou `arm64`, `riscv64`, os `i?86` e o ARM de 32 bits);
   - a arquitetura vem da primeira parte da plataforma do pacote ou, sem `target`, da máquina que fez o build;
   - um servidor diferente para o host com a mensagem `o servidor é <m>, e o pacote é para <arquitetura>`;
   - com uma arquitetura que o deploy não conhece, ou no `--rollback`, que não envia pacote, não há conferência.
4. **Fora deste incremento:**
   - conferir a libc do servidor (um binário `gnu` num servidor musl, ou uma glibc antiga; o servidor sem glibc chegou no [ADR 0324](0324-glibc-no-preflight.md), e a glibc antiga continua de fora);
   - uma plataforma por host;
   - o `--target` no `rors deploy k8s` (a imagem é construída pelo `Dockerfile`).

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Descobrir a arquitetura do servidor e compilar para ela | O deploy compilaria uma vez por arquitetura e precisaria do toolchain de cada uma; a plataforma é uma decisão do projeto, que fica no repositório |
| Conferir só depois de enviar, rodando o binário com `--version` | O envio já teria acontecido; o `uname -m` no preflight custa um comando e evita o envio |
| Recusar arquiteturas desconhecidas | Bloquearia plataformas válidas que o deploy só não sabe nomear; a conferência protege o caso comum, sem impedir o raro |

## Consequências

- **Positivas:**
  - o deploy para servidores ARM sai do mesmo comando;
  - um servidor errado é recusado antes de qualquer mudança nele.
- **Negativas:**
  - a pessoa instala a plataforma (`rustup target add`) e o linker na máquina do deploy;
  - a libc do servidor continua sem conferência.
- **Verificação:**
  - os testes cobrem a validação da chave, a conferência do pacote do `--skip-build` e o trecho do preflight, que roda no host antes do envio e não roda no `--rollback`;
  - o trecho de shell foi executado num `sh` real com o `uname` simulado: segue no `aarch64` e para com a mensagem e a saída 3 no `x86_64`;
  - a ligação dentro do `run` (o build com a plataforma e a escolha dos nomes) não tem teste automatizado, como o resto do `run`, que fala com o `ssh` de verdade.
