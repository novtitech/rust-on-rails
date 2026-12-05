# 0001. Arquitetura de Fatias Progressivas em vez de MVC

- **Status:** Aceita
- **Data:** 2026-12-05
- **Relacionados:** [02-analise-arquitetural](../02-analise-arquitetural.md), [03-arquitetura-interna](../03-arquitetura-interna.md)

## Contexto

O MVC espalha uma funcionalidade por camadas técnicas (models, controllers, views), o que dificulta a leitura por humanos e agentes de IA e incentiva controllers e models gordos. O framework precisa escalar de um CRUD simples a domínios complexos sem reescrita.

## Decisão

Adotamos a Arquitetura de Fatias Progressivas: fatias verticais em `src/features/<fatia>/`, actions (uma função por caso de uso) no lugar de controllers, CQRS leve (GET/HEAD são queries; os demais métodos, commands), portas e adaptadores nas fronteiras e cinco níveis de complexidade por fatia.

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| MVC clássico | Acoplamento por camada técnica, controllers gordos |
| Clean/Onion completas | Cerimônia excessiva para casos simples |
| CQRS completo com event sourcing | Complexidade desnecessária como padrão; continua disponível por fatia |

## Consequências

- Positivas: contexto local para agentes, geradores simples, testes por fatia.
- Negativas e riscos: desenvolvedores vindos do Rails precisam reaprender o vocabulário (mitigado pelo alias `rors g controller`, que explica a alternativa).
- Migração e compatibilidade: não se aplica (decisão fundadora).
