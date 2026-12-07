# 0040. Unidade systemd do `rors-proxy` impressa pelo próprio binário (M6.13)

- **Status:** Proposta
- **Data:** 2026-12-07
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/11 §11.4](../11-deploy.md#114-suporte-nativo-por-alvo), [ADR 0032](0032-unidades-systemd.md), [ADR 0038](0038-rors-proxy.md), [ADR 0039](0039-deploy-sem-janela-pelo-proxy.md)

## Contexto

O deploy sem janela (ADR 0039) supõe o `rors-proxy` rodando como serviço, com o socket de controle numa pasta sem acesso para outros (ADR 0038) e o usuário do deploy no grupo do socket. Sem uma unidade pronta, cada servidor monta a sua, e é fácil errar a permissão da pasta, a capability da porta 80 ou o prazo de parada, que precisa cobrir o drain.

O proxy é um só por servidor e atende vários apps, então a unidade não pertence a um projeto: não cabe no `rors generate systemd` (ADR 0032).

## Decisão

1. **`rors-proxy unit [--binary /usr/local/bin/rors-proxy] [--config /etc/rors-proxy/proxy.toml]`** imprime a unidade na saída padrão, sem gravar nada. Os passos de instalação vão comentados no topo.
2. **A unidade:**
   - roda como o usuário `rors-proxy`, com `NoNewPrivileges` e só `CAP_NET_BIND_SERVICE`, para as portas 80 e 443;
   - `RuntimeDirectory=rors-proxy` com modo `0750`: o socket `/run/rors-proxy/control.sock` (`0660`) só é alcançado pelo proxy e pelo grupo `rors-proxy`, onde entra o usuário do deploy. Isso atende à checagem da pasta do ADR 0038;
   - `StateDirectory=rors-proxy` (`0700`) para o `state.json`;
   - `SupplementaryGroups=rors-proxy-tls`: as chaves TLS ficam nesse grupo, separado do grupo do socket, para que o usuário do deploy nunca as leia (ADR 0041);
   - `ExecStartPre` com `rors-proxy check`: um `proxy.toml` inválido falha no início, com a mensagem no journal;
   - `TimeoutStopSec=45`, acima do `server.drain_timeout` padrão (30 s), e `LimitNOFILE=65536`, que comporta o `server.max_connections` padrão;
   - o mesmo hardening das unidades do app (ADR 0032).
3. **Validação:** `--binary` e `--config` precisam ser absolutos e só com letras, dígitos, `/`, `_`, `-` e `.`. Um `%`, `$`, espaço ou quebra de linha seria interpretado pelo systemd (`RORS-PROXY-001`).

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| Gerar a unidade no `rors generate systemd` do app | O proxy é do servidor, não de um app. Dois apps no mesmo servidor gerariam duas unidades iguais |
| Arquivo de unidade junto do crate, para copiar | Fica fora de sincronia com o binário instalado. Impresso pelo binário, ele vem sempre da mesma versão |
| `rors-proxy install` gravando em `/etc/systemd/system` | Exige root e esconde o que é instalado. Imprimir deixa a pessoa revisar antes |

## Consequências

- **Positivas:** a instalação do proxy fica em poucos comandos, com a permissão do socket e o prazo de parada certos.
- **Negativas e riscos:** quem está no grupo `rors-proxy` troca o tráfego de todos os apps do servidor (já era assim no ADR 0038).
- **Migração e compatibilidade:** subcomando novo; nada muda para quem já roda o proxy de outro jeito.
