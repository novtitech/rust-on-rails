# 0228. `HTTPRoute` do Gateway API no `rors deploy k8s`

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0224](0224-deploy-k8s-kustomize.md), [docs/11 §Kubernetes](../11-deploy.md#kubernetes)

## Contexto

O `rors deploy k8s --eject kustomize --host` (ADR 0224) gera um `Ingress` com TLS. A docs/11 planeja "`Ingress` ou Gateway API". O Gateway API (`gateway.networking.k8s.io/v1`) é o sucessor do Ingress. Ele separa o que é da plataforma do que é do app:
- o Gateway, com os listeners, os certificados e a política, fica com quem opera o cluster;
- o `HTTPRoute`, que liga um domínio a um Service, fica com o app.

Em clusters que já o usam, um `Ingress` gerado ou é ignorado ou exige um controlador a mais.

## Decisão

1. **`--gateway <[namespace/]nome>`, junto do `--host`, gera `deploy/k8s/httproute.yaml` no lugar do `ingress.yaml`:**

   | Campo | Valor |
   |---|---|
   | `parentRefs` | o Gateway informado, com o `namespace` só quando dado |
   | `hostnames` | o domínio do `--host` |
   | `matches` | `PathPrefix /` |
   | `backendRefs` | o Service `<app>` na porta 80 (a do Service, não a do contêiner) |

   O `httproute.yaml` entra na `kustomization.yaml`. Um ou outro: nunca os dois.
2. **O TLS fica no Gateway:** o certificado e o redirecionamento do HTTP para o HTTPS são do listener do Gateway, que a plataforma mantém. O comentário do arquivo lembra que o listener precisa aceitar rotas do namespace do app (`allowedRoutes`).
3. **Entrada conferida:** cada parte de `[namespace/]nome` é um rótulo DNS (minúsculas, dígitos e `-`, até 63). Uma barra a mais, uma parte vazia ou uma maiúscula é recusada com o formato esperado. Sem `--host`, a CLI recusa o `--gateway`.
4. **Fora deste incremento:**
   - gerar o próprio Gateway;
   - o `sectionName` de um listener específico (chegou no [ADR 0323](0323-listener-do-gateway.md), com `--gateway [namespace/]nome:listener`);
   - o `ReferenceGrant`;
   - os filtros (cabeçalhos, redirecionamentos);
   - divisão de tráfego para canary.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Gerar o Gateway junto | O Gateway e seus certificados são da plataforma e servem a vários apps; um app que cria o próprio Gateway sobe um balanceador a mais |
| Gerar o `Ingress` e o `HTTPRoute` juntos | Dois caminhos para o mesmo domínio, com dois controladores disputando o tráfego |
| Exigir sempre o namespace do Gateway | Gateway no mesmo namespace do app é comum em clusters pequenos |
| `backendRefs` na porta do contêiner | O `backendRef` aponta para o Service, cuja porta é 80; a do contêiner não existe no Service |

## Consequências

- Em clusters com o Gateway API, o app publica o domínio sem `Ingress` e sem cuidar de certificados.
- O formato foi conferido como YAML. Nenhum controlador do Gateway API rodou no desenvolvimento deste incremento.
