# 0323. Listener do Gateway no `HTTPRoute`

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/11](../11-deploy.md), [ADR 0224](0224-deploy-k8s-kustomize.md), [ADR 0228](0228-gateway-api.md)

## Contexto

O `rors deploy k8s --eject kustomize --host <domínio> --gateway [namespace/]nome` gera um `HTTPRoute` preso ao Gateway da plataforma (ADR 0228). Sem `sectionName`, a rota se liga a todos os listeners do Gateway que a aceitam. Um Gateway costuma ter vários listeners:
- o `http` da porta 80, que só redireciona;
- o `https` da 443, com o certificado;
- às vezes um interno.

Uma rota ligada a todos responde também no `http`, sem TLS, quando o listener aceita rotas do namespace. Só a edição à mão do arquivo gerado prendia a rota a um listener. O ADR 0228 deixou o `sectionName` de fora.

## Decisão

1. **`--gateway [namespace/]nome[:listener]`:** o listener depois de `:` vira o `sectionName` do `parentRef`, e só ele recebe a rota.

   ```yaml
   parentRefs:
     - name: publico
       namespace: infra
       sectionName: https
   ```

   O comentário do arquivo diz o listener: `# Liga loja.exemplo.com.br ao listener https do Gateway infra/publico`.
2. **Sem `:listener`, nada muda:** o `parentRef` sai sem `sectionName`, como antes.
3. **Entrada conferida,** com a regra do `SectionName` do Gateway API:
   - rótulos DNS (minúsculas, dígitos e `-`, até 63) separados por `.`;
   - até 253 caracteres no total.

   São recusados, com o formato esperado e antes de escrever qualquer arquivo:
   - um listener vazio;
   - maiúsculas;
   - um segundo `:`;
   - um `.` sobrando;
   - espaço.
4. **Uma opção só.** O listener faz parte da referência ao Gateway, como o namespace, e o `--gateway` continua exigindo o `--host`.
5. **Fora deste incremento:**
   - o `port` do `parentRef`;
   - mais de um Gateway ou listener na mesma rota.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Uma opção `--gateway-listener` | Duas opções para uma referência só; o namespace já vai junto do nome |
| `#listener` como separador | O `#` começa um comentário no shell sem aspas |
| Prender sempre ao listener `https` | Os nomes dos listeners são da plataforma, e um Gateway sem `https` deixaria a rota sem pai |

## Consequências

- **Positivas:**
  - a rota fica só no listener com TLS, sem editar o arquivo gerado.
- **Negativas:**
  - um listener com nome errado deixa a rota sem pai (`Accepted: False` no status), e só o cluster diz isso: o `rors` não lê o Gateway.

## Verificação

- **Testes unitários** (`rors-cli/src/k8s.rs`):
  - `a_gateway_listener_becomes_the_section_name_of_the_route` confere:
    - o `sectionName` com e sem namespace;
    - um listener com `.` e `-`;
    - o maior nome aceito (253);
    - o comentário;
    - a ausência sem `:listener`;
  - `a_gateway_needs_a_host_and_a_valid_reference` passa a recusar `infra/publico:`, `:HTTPS`, `:a:b`, `:a..b`, `:.a`, `:a b` e um listener de 255 caracteres.
- **Num projeto gerado:**
  - `rors deploy k8s --eject kustomize --host loja.exemplo.com.br --gateway infra/publico:https` escreveu o `deploy/k8s/httproute.yaml` com o `parentRef` acima, que o PyYAML leu como `[{'name': 'publico', 'namespace': 'infra', 'sectionName': 'https'}]`;
  - `--gateway infra/publico:HTTPS` saiu com código 1, sem arquivos: `✗ Gateway inválido \`infra/publico:HTTPS\`: use \`nome\`, \`namespace/nome\` ou \`namespace/nome:listener\`, em minúsculas, como \`infra/publico\` ou \`infra/publico:https\``.
- **Provas de falha:** os testes quebram com cada defeito injetado:
  - sem o `sectionName` no arquivo;
  - sem o limite de 253;
  - o listener sem `.`;
  - o listener sem conferência.
