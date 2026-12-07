# 0059. `rors-bench dx`: tempo do CRUD e do reinício medidos com o `rors` de verdade

- **Status:** Proposta
- **Data:** 2026-12-07
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/13 §13.3](../13-roadmap.md#133-mvp-versão-0x-8-meses), [ADR 0051](0051-rors-server-com-reinicio.md), [ADR 0056](0056-benchmark-de-overhead.md), [ADR 0042](0042-generate-scaffold.md)

## Contexto

Dois critérios de saída do MVP (docs/13 §13.3) são tempos:

- CRUD completo (`new` → `scaffold` → `server`) em menos de 10 minutos;
- reinício após mudança estrutural em menos de 5 s em projeto médio.

Nenhum dos dois tinha medição. O ADR 0056 mede o overhead por requisição, não o fluxo de quem desenvolve. Ao medir à mão, apareceu também um defeito: o `rors server` deixava a aplicação órfã quando só a CLI recebia `SIGTERM`. Ele foi corrigido no ADR 0051 (item 6) antes desta medição, que encerra a CLI a cada rodada.

## Decisão

1. **Subcomando `rors-bench dx`** no crate do ADR 0056:

   ```text
   cargo run --release -p rors-bench -- dx --rors <binário> --rors-path <crates/rors> \
       [--records N] [--restarts N] [--target-dir DIR] [--keep] [--json]
   ```

2. **O que é medido.** O binário `rors` de verdade roda num projeto novo, numa pasta temporária apagada no fim (`--keep` a mantém):
   - **CRUD:** `rors new` (fullstack), `rors g scaffold` de N Records (`--records`, padrão 10, de 1 a 50, cada um com `name:string` e `price_cents:integer`), `rors db setup` (a primeira compilação), `rors contracts` e `rors server` até o `GET /products` em JSON responder `200`. O relatório traz cada etapa e a soma;
   - **reinício:** com o servidor no ar, `rors g action products extra_<i>` cria uma rota nova, uma mudança estrutural. Mede-se do comando até a rota responder com qualquer status que não seja `404` nem `503`: a action gerada responde `501` até ser escrita. Repete `--restarts` vezes (padrão 3, de 1 a 10) e informa a mediana.
3. **O que fica de fora:**
   - o tempo de quem digita os comandos;
   - o `npm install`, porque o servidor responde em JSON sem o Vite;
   - o download dos crates. A compilação "do zero" usa uma pasta de compilação vazia, mas o registro local do `cargo` já tem os crates baixados.
4. **Compilação do zero ou reaproveitada.**
   - Sem `--target-dir`, a pasta de compilação começa vazia e o relatório marca `cold_build: true`.
   - Com `--target-dir`, ela é reaproveitada, como na máquina de quem já usa o RoRs.
5. **"Projeto médio" fica explícito.** O relatório traz `records` e `project_rust_lines` (linhas dos `.rs` de `src/`), porque o tempo do reinício cresce com o tamanho do crate da aplicação. Uma afirmação sobre o critério precisa dizer o tamanho medido.
6. **Ambiente isolado:** as variáveis `RORS*` de quem mede não chegam aos comandos. O `rors server` é encerrado no fim, mesmo depois de um erro, e a aplicação encerra junto pelo ADR 0051.
7. **`--json`** devolve `{tool, rors_version, records, project_rust_lines, cold_build, steps: [{step, seconds}], crud_seconds, restarts_seconds, restart_median_seconds}`.
8. **Testes.** Os argumentos, a leitura da linha de status HTTP, os nomes dos Records e a mediana têm testes unitários. O teste de fumaça confere que argumentos inválidos saem com `2` antes de criar qualquer projeto. O fluxo completo compila um projeto inteiro e não roda no `cargo test`.

## Medições

Intel Core i5-9400F (6 núcleos), Linux, `rustc 1.100.1`, binário `rors` em depuração e `rors-bench` em `release`.

10 Records, pasta de compilação vazia:

```text
rors-bench dx 0.4.0 · 10 Records (1762 linhas de Rust em src/) · compilação do zero

ETAPA                          SEGUNDOS
new                                0.00
scaffold ×10                       0.18
db setup                          41.38
contracts                          1.23
server até o primeiro 200          0.21
CRUD (soma)                       43.00

reinício após uma rota nova: mediana 3.09s (3.38, 3.09, 2.91)
```

10 Records, pasta de compilação reaproveitada:

```text
rors-bench dx 0.4.0 · 10 Records (1762 linhas de Rust em src/) · pasta de compilação reaproveitada

ETAPA                          SEGUNDOS
new                                0.01
scaffold ×10                       0.23
db setup                          21.06
contracts                          1.42
server até o primeiro 200          0.20
CRUD (soma)                       22.92

reinício após uma rota nova: mediana 3.07s (3.47, 3.07, 2.89)
```

30 Records, pasta de compilação reaproveitada:

```text
rors-bench dx 0.4.0 · 30 Records (5100 linhas de Rust em src/) · pasta de compilação reaproveitada

ETAPA                          SEGUNDOS
new                                0.01
scaffold ×30                       0.56
db setup                          22.79
contracts                          2.26
server até o primeiro 200          0.21
CRUD (soma)                       25.82

reinício após uma rota nova: mediana 6.17s (7.63, 6.17, 5.95)
```

Como ler esses números:

- **CRUD.** O tempo de máquina fica abaixo de 1 minuto mesmo com a compilação do zero. Os 10 minutos do critério sobram para quem digita e para o `npm install`, mas esse tempo humano não foi medido.
- **Reinício com 10 Records.** A mediana fica em cerca de 3 s, dentro dos 5 s.
- **Reinício com 30 Records.** A mediana passa de 6 s, fora do critério. Quase todo o tempo é o `cargo build` do crate da aplicação depois da action nova (cerca de 4,8 s medidos à parte). O resto é a varredura (400 ms), a espera por mais mudanças (250 ms) e o boot (cerca de 0,4 s).
  - Com `[profile.dev] debug = "line-tables-only"` no projeto, esse build caiu para cerca de 4,0 s; com `debug = 0`, para cerca de 3,9 s.
  - Mudar o perfil gerado tira informação do depurador e fica para uma decisão própria.
- **Situação do critério.** Ele está cumprido para um projeto de cerca de 1 800 linhas e não para um de cerca de 5 000. O "projeto médio" do docs/13 continua sem definição numérica, e esta medição não o declara cumprido.

### Depois do ADR 0060

A causa do reinício lento com 30 Records era o maquinário genérico do Axum instanciado uma vez por action. O ADR 0060 o instancia uma vez só. Com a pasta de compilação reaproveitada:

- 10 Records: reinício com mediana de 2,26 s (antes 3,07 s) e CRUD em 11,60 s;
- 30 Records: reinício com mediana de 3,72 s (antes 6,17 s) e `db setup` em 10,67 s (antes 22,79 s).

Com a compilação do zero e 10 Records, o CRUD levou de 49 a 59 s em duas execuções. Elas rodaram com a máquina carregada por outros processos (carga média de 7 a 9 em 6 núcleos), e o tempo é quase todo a compilação das dependências, que o ADR 0060 não muda.

O critério de reinício passa a valer até 30 Records (cerca de 5 100 linhas). O "projeto médio" continua sem definição numérica no docs/13.

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| Script de shell no repositório | Só roda em Unix, e o formato da saída não teria contrato nem teste. O `rors-bench` já é o lugar das medições (ADR 0056) |
| Medir com a pasta de compilação do workspace | Mistura os artefatos do projeto medido com os do framework e esconde a compilação do zero |
| Contar só o `cargo build` no reinício | Esconde a varredura, a espera e o boot, que quem desenvolve sente. A medição vai do comando até a resposta |
| Rodar o fluxo completo no `cargo test` | Compila um projeto inteiro: minutos de CI e dependência de máquina. Os testes conferem as partes puras e os argumentos |

## Consequências

- **Positivas:**
  - os dois critérios de tempo têm número reproduzível com um comando;
  - o tamanho do projeto acompanha cada número;
  - a medição já apontou um defeito, corrigido no ADR 0051, e o próximo gargalo, o build do crate da aplicação.
- **Negativas e riscos:**
  - os números variam com a máquina, o disco e a carga;
  - a compilação "do zero" não inclui o download dos crates.
- **Fora deste incremento:**
  - reduzir mais o reinício em projetos maiores (perfil de depuração gerado, varredura mais curta, hot-patch do docs/03 §3.7). O ADR 0060 já tirou o maior custo;
  - definir o "projeto médio" em números no docs/13;
  - medir o fluxo com o `npm install` e o Vite.
- **Migração e compatibilidade:** subcomando novo num crate sem publicação; nenhuma API muda.
