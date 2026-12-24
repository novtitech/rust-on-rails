//! Catálogo dos códigos de erro estáveis `RORS-<ÁREA>-<NNN>`: o que significam e como corrigir.
//!
//! Usado por `rors explain <código>` e pela ferramenta `explain` do `rors mcp`. Todo código
//! emitido pelos crates do framework precisa estar aqui (há um teste que confere).

/// Documentação de um código de erro.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ErrorDoc {
    /// Código estável, ex.: `RORS-DB-012`.
    pub code: &'static str,
    /// O que aconteceu, em uma frase.
    pub summary: &'static str,
    /// Como corrigir.
    pub fix: &'static str,
    /// Documento de `docs/` com os detalhes.
    pub doc: &'static str,
}

/// O código `code` (sem diferenciar maiúsculas), se existir.
pub fn explain(code: &str) -> Option<&'static ErrorDoc> {
    CATALOG.iter().find(|e| e.code.eq_ignore_ascii_case(code.trim()))
}

macro_rules! catalog {
    ($($code:literal, $doc:literal, $summary:literal, $fix:literal;)*) => {
        /// Todos os códigos emitidos por esta versão do framework, em ordem.
        pub const CATALOG: &[ErrorDoc] = &[$(ErrorDoc { code: $code, summary: $summary, fix: $fix, doc: $doc }),*];
    };
}

catalog! {
    "RORS-AI-001", "docs/14-ia-nativa.md", "Alteração em zona protegida (`[ai.protected]` no `rors.toml`, o próprio `rors.toml` ou uma isenção de segurança em `config/*.toml`) sem aprovação humana registrada.",
        "Uma pessoa revisa a mudança e cada commit que a traz recebe o trailer `Approved-By: Nome <email>` (e passa pela revisão do PR). Mudanças ainda fora de commit nunca contam como aprovadas.";
    "RORS-AI-002", "docs/14-ia-nativa.md", "A ferramenta do `rors mcp` exige o perfil `develop` (o servidor está em `read`).",
        "Peça a um humano para liberar com `[ai.permissions] default = \"develop\"` no `rors.toml`, ou use o modo sem efeito (`generate` sem `apply`).";
    "RORS-AI-003", "docs/14-ia-nativa.md", "Valor inválido numa chave de `[ai]` do `rors.toml`, ou a chave veio de outra camada; o `rors` usou o padrão seguro.",
        "Use `read` ou `develop` em `ai.permissions.default`, `true`/`false` em `ai.mcp.audit` e listas de nomes existentes em `ai.mcp.tools.disable`, `ai.skills.disable` e `ai.adapters`, inteiros em `ai.budgets.*`, tudo no `rors.toml`.";
    "RORS-AI-004", "docs/14-ia-nativa.md", "`rors mcp --profile` pediu um perfil acima do configurado no projeto.",
        "O `--profile` só restringe. Para ampliar, altere `ai.permissions.default` no `rors.toml` (decisão humana).";
    "RORS-AI-005", "docs/14-ia-nativa.md", "`db_migrate` só roda no banco de desenvolvimento.",
        "Remova `RORS_ENV` diferente de `development` e as variáveis `RORS__DATABASE__*` do processo do `rors mcp`; staging e produção migram fora do agente.";
    "RORS-AI-006", "docs/14-ia-nativa.md", "Código de erro, documento ou recurso não encontrado.",
        "Confira o nome; `docs_search` encontra documentos e `rors explain` lista os códigos parecidos.";
    "RORS-AI-007", "docs/14-ia-nativa.md", "A ferramenta precisa de um projeto RoRs e o `rors mcp` não está em um.",
        "Rode o `rors mcp` dentro do projeto (diretório com `rors.toml`), como no `.mcp.json` gerado.";
    "RORS-AI-008", "docs/14-ia-nativa.md", "Argumentos inválidos para a ferramenta do `rors mcp`.",
        "Confira o `inputSchema` da ferramenta em `tools/list`; a mensagem indica o campo.";
    "RORS-AI-009", "docs/14-ia-nativa.md", "A auditoria do `rors mcp` está ligada e não pôde ser gravada; a ferramenta com efeito não rodou.",
        "Libere a escrita em `.rors/ai/` (permissões, disco) ou, por decisão humana, desligue com `ai.mcp.audit = false`.";
    "RORS-AI-010", "docs/14-ia-nativa.md", "O `AGENTS.md` de uma fatia (ou o `web/AGENTS.md`) está ausente, fora de sincronia com o `slice.toml` (ou com as páginas e componentes de `web/src`) ou sem os marcadores do bloco gerado.",
        "Rode `rors ai sync`. Num `AGENTS.md` escrito à mão, acrescente `<!-- rors:begin slice -->` e `<!-- rors:end slice -->` (no `web/AGENTS.md`, `rors:begin web` e `rors:end web`) onde o bloco gerado deve ficar; o resto do arquivo não é tocado.";
    "RORS-AI-011", "docs/14-ia-nativa.md", "Skill do projeto em `.rors/ai/skills/` inválida; ela foi ignorada.",
        "Use `.rors/ai/skills/<nome>/SKILL.md` com cabeçalho `---` contendo `name: <nome>` (igual à pasta; minúsculas, dígitos e hífens) e `description`, até 64 KiB.";
    "RORS-AI-012", "docs/14-ia-nativa.md", "Memória do projeto obsoleta: um arquivo ou símbolo citado em `refs` (ou a fatia do `scope`) não existe mais.",
        "Revise a memória em `.rors/ai/memory/`: atualize `refs` e `verified_at`, ou apague-a, via PR. Até lá ela fica fora de `memory_search`.";
    "RORS-AI-013", "docs/14-ia-nativa.md", "Arquivo de memória em `.rors/ai/memory/` inválido.",
        "Corrija o cabeçalho (`id`, `type: convention|gotcha` igual à pasta, `scope`, `refs: [caminho, \"caminho#símbolo\"]`, `verified_at: AAAA-MM-DD`) ou o `id` repetido.";
    "RORS-AI-014", "docs/14-ia-nativa.md", "O agente chamou uma ferramenta do `rors mcp` desligada em `[ai.mcp.tools] disable` no `rors.toml`.",
        "Siga sem a ferramenta (ela também some do `tools/list`). Para religá-la, um humano a tira de `disable` no `rors.toml`; `config/*.toml` e variáveis `RORS__…` não mudam essa lista.";
    "RORS-AI-015", "docs/14-ia-nativa.md", "Arquivo de `src/` acima do orçamento de linhas (`[ai.budgets] max_file_lines`, 400 por padrão); arquivos grandes degradam a precisão dos agentes.",
        "Divida o arquivo por responsabilidade (actions, records, domain…) ou ajuste `max_file_lines` no `rors.toml` (0 desliga). É aviso do `rors verify`, não falha.";
    "RORS-AI-016", "docs/14-ia-nativa.md", "Função de `src/` acima do orçamento de linhas (`[ai.budgets] max_fn_lines`, 60 por padrão), da assinatura ao fim do corpo; testes não contam.",
        "Extraia partes com nome próprio (validação, montagem da resposta, consulta) ou ajuste `max_fn_lines` no `rors.toml` (0 desliga). É aviso do `rors verify`, não falha.";
    "RORS-AI-017", "docs/14-ia-nativa.md", "O bloco das zonas protegidas no `.github/CODEOWNERS` não corresponde a `[ai.protected]` (`owners` e `paths`) do `rors.toml`.",
        "Rode `rors ai sync`: ele troca só o bloco entre `# rors:begin protected` e `# rors:end protected`. Não edite o bloco à mão.";
    "RORS-AI-018", "docs/14-ia-nativa.md", "Função de `src/` com complexidade ciclomática acima do orçamento (`[ai.budgets] max_complexity`, 15 por padrão): 1 + cada `if`, laço, braço de `match` além do primeiro, `&&` e `||`; testes não contam.",
        "Separe os caminhos em funções com nome próprio (validação, cada caso do `match`) ou ajuste `max_complexity` no `rors.toml` (0 desliga). É aviso do `rors verify`, não falha.";
    "RORS-AI-019", "docs/14-ia-nativa.md", "O `generate` do `rors mcp` com `apply: true` gravaria em zona protegida (`[ai.protected]` no `rors.toml`: um caminho de `paths`, o próprio `rors.toml` ou uma linha nova com um trecho de `patterns`).",
        "Use o `generate` sem `apply` para mostrar a simulação e deixe uma pessoa rodar o gerador (`rors g …`) e aprovar a mudança no commit (`Approved-By:`). Nada foi gravado.";
    "RORS-AI-020", "docs/14-ia-nativa.md", "Uma fatia mudou uma ação de comando (action que não é `GET`), uma policy ou o domínio sem nenhum teste dela no diff (`[ai.quality] require_tests_for`).",
        "Acrescente um teste da fatia no mesmo diff (`tests/<fatia>.rs`, um teste que use a fatia ou uma rota dela, ou `#[test]` no código da fatia), ou ajuste `require_tests_for` no `rors.toml` (`[]` desliga). É aviso do `rors verify`, não falha.";
    "RORS-ARCH-001", "docs/02-analise-arquitetural.md", "Uma fatia usa algo de outra fora da API pública: um submódulo (`catalog::records::Product`) ou um nome fora de `public` no `slice.toml` da outra.",
        "Reexporte o item no `mod.rs` da outra fatia (`pub use records::Product;`) e use `crate::features::<fatia>::<Item>`; com `slice.toml`, acrescente o nome a `public`.";
    "RORS-ARCH-002", "docs/02-analise-arquitetural.md", "A fatia tem `slice.toml` e usa outra que não está em `depends_on`.",
        "Acrescente a fatia a `depends_on` ou troque a chamada direta por um evento que a outra fatia publica.";
    "RORS-ARCH-003", "docs/02-analise-arquitetural.md", "O domínio (`domain.rs` ou `domain/`) usa banco, web ou I/O (`rors::record`, `rors::prelude`, `sqlx`, `tokio`, `std::fs`…).",
        "Deixe o domínio puro: receba os dados como argumentos e devolva o resultado; o I/O fica na action ou num adaptador.";
    "RORS-ARCH-004", "docs/02-analise-arquitetural.md", "Uma fatia usa `crate::infra` diretamente.",
        "Declare uma porta (trait) na fatia, use-a por `ctx.get::<dyn Porta>()` e registre o adaptador em `src/lib.rs` com `.provide::<dyn Porta>(..)`.";
    "RORS-ARCH-005", "docs/02-analise-arquitetural.md", "`slice.toml` inválido: sintaxe, chave desconhecida, `name` diferente da pasta, `level` fora de 1 a 5 ou `depends_on` com fatia inexistente.",
        "Use `[slice]` com `name`, `level`, `depends_on` e `public` (docs/02 §2.4).";
    "RORS-ARCH-006", "docs/02-analise-arquitetural.md", "Dependência cíclica entre fatias.",
        "Uma das fatias deve reagir a um evento da outra em vez de chamá-la, ou o código comum vai para `src/shared/`.";
    "RORS-ARCH-007", "docs/06-estrutura-de-pastas.md", "`[architecture]` inválido no `rors.toml`: seção malformada, chave desconhecida, `enforce_boundaries` que não é booleano ou `default_slice_level` fora de 1 a 5.",
        "Use `[architecture]` com `enforce_boundaries = true | false` e `default_slice_level = 1..5`. Enquanto o valor for inválido, as fronteiras são exigidas e o nível padrão é 1.";
    "RORS-AUTH-001", "docs/09-seguranca.md", "Parâmetros do Argon2id inválidos em `rors::auth::Passwords`.",
        "Ajuste `[security.password]` (`memory_kib`, `iterations`, `parallelism`, `max_concurrent`) para a faixa da mensagem; `rors config explain security.password.memory_kib` mostra o padrão.";
    "RORS-AUTH-002", "docs/09-seguranca.md", "Senha vazia ou longa demais (`422`).",
        "Envie uma senha de 1 a 1024 bytes; para limites de tamanho e força próprios, valide no changeset antes de calcular o hash.";
    "RORS-AUTH-003", "docs/09-seguranca.md", "Hash de senha guardado inválido (não é uma string PHC do Argon2) ou falha ao calcular o hash.",
        "Confira a coluna que guarda o hash: ela precisa conter o texto de `PasswordHash::as_str()` sem alterações (`$argon2id$v=19$...`). Hashes de outros algoritmos precisam de migração. Um hash recusado sem cálculo (custo acima de 4 vezes o atual, ou `argon2d`) aparece no log com este código.";
    "RORS-AUTH-004", "docs/09-seguranca.md", "`ctx.passwords()` chamado sem o serviço de senhas registrado.",
        "Chame `.passwords()` em `App::builder()` (com `use rors::prelude::*`); ele monta o `Passwords` de `[security.password]` uma vez, no boot.";
    "RORS-AUTH-005", "docs/09-seguranca.md", "Armazenamento de sessões indisponível ou com erro (`503`).",
        "Confira o serviço registrado como `dyn SessionStore` (banco, Redis…) e os logs da requisição; sem armazenamento, a sessão não é lida nem gravada e a requisição falha fechada.";
    "RORS-AUTH-006", "docs/09-seguranca.md", "`Session` usada numa rota fora da pilha padrão de middleware.",
        "Declare a rota com `#[action]`, ou use `.routes(..)` do `AppBuilder`, que passa pela pilha padrão; a sessão é montada pelo middleware.";
    "RORS-AUTH-007", "docs/09-seguranca.md", "Dados da sessão grandes demais (identificador acima de 256 bytes ou valores acima de 4 KiB).",
        "Guarde na sessão só identificadores e preferências pequenas; dados maiores ficam no banco, referenciados pelo id.";
    "RORS-AUTH-008", "docs/09-seguranca.md", "O gerador de números aleatórios do sistema operacional falhou ao criar um token.",
        "Confira se o processo tem acesso à fonte de aleatoriedade do sistema (`getrandom`, `/dev/urandom`); o token não é gerado e a operação falha fechada.";
    "RORS-CACHE-001", "docs/03-arquitetura-interna.md", "`[cache]` inválida: `store` fora de `memory` e `null`, `max_entries` fora de 1 a 10 milhões ou `max_value_bytes` fora de 1 byte a 64 MiB; a aplicação não sobe.",
        "Use `cache.store = \"memory\"` (ou `\"null\"` para desligar) e limites dentro da faixa; `rors config explain cache.store` mostra cada chave.";
    "RORS-CACHE-002", "docs/03-arquitetura-interna.md", "Chave de cache inválida: vazia, acima de 250 bytes ou com caracteres de controle.",
        "Monte a chave com partes curtas e estáveis (`produtos:42:resumo`); para entrada longa do usuário, use um hash dela na chave, não o texto.";
    "RORS-CACHE-003", "docs/03-arquitetura-interna.md", "Valor que não vira JSON, ou maior que `cache.max_value_bytes` depois de convertido.",
        "Guarde no cache só dados pequenos e serializáveis (o resultado de uma consulta, não o arquivo); aumente `cache.max_value_bytes` se o limite for baixo para o caso.";
    "RORS-CACHE-004", "docs/03-arquitetura-interna.md", "O valor guardado não corresponde ao tipo pedido no `get` (a mesma chave usada para tipos diferentes, ou o tipo mudou num deploy).",
        "Use uma chave por tipo e inclua uma versão nela (`produtos:v2:42`) quando o formato mudar; o valor antigo vence pelo prazo.";
    "RORS-CACHE-005", "docs/03-arquitetura-interna.md", "`ctx.cache()` chamado numa aplicação sem o cache.",
        "Chame `.cache()` em `App::builder()` (com `[cache]` na configuração, ou os padrões).";
    "RORS-CACHE-006", "docs/03-arquitetura-interna.md", "O serviço do cache falhou ao ler, guardar ou apagar um valor (no `database`, o banco fora do ar ou sem a tabela `rors_cache`).",
        "Crie a tabela numa migration com `rors::cache::create_cache_table(m)` e rode `db migrate`; confira a conexão com `rors doctor`. O `fetch` não falha por isso: calcula o valor e registra a falha no log.";
    "RORS-CFG-001", "docs/17-configuracao-e-modularidade.md", "Chave de configuração desconhecida.",
        "Corrija o nome (a mensagem sugere o mais próximo) ou consulte `rors config explain <chave>`.";
    "RORS-CFG-002", "docs/17-configuracao-e-modularidade.md", "Valor de configuração inválido (tipo ou faixa).",
        "Ajuste o valor indicado; `rors config show <chave> --origin` mostra de qual arquivo ou variável ele veio.";
    "RORS-CFG-003", "docs/17-configuracao-e-modularidade.md", "A seção `[settings]` não corresponde ao struct de `.settings::<T>()`.",
        "Acrescente os campos obrigatórios ou remova os desconhecidos de `[settings]`.";
    "RORS-CFG-004", "docs/17-configuracao-e-modularidade.md", "`web.request_id_header` não é um nome de cabeçalho HTTP válido.",
        "Use um nome só com letras, dígitos e `-` (ex.: `x-request-id`).";
    "RORS-CONTRACT-001", "docs/05-frontend.md", "Dois tipos com `#[derive(Contract)]` têm o mesmo nome em TypeScript.",
        "Renomeie um dos tipos Rust ou dê outro nome TypeScript com `#[contract(rename = \"OutroNome\")]`.";
    "RORS-CONTRACT-002", "docs/05-frontend.md", "Nomes de rotas incompatíveis para o `routes.ts`.",
        "Um nome de rota não pode ser prefixo de outro (`products` e `products.show`) nem ter segmento vazio: renomeie a rota em `#[action(..., name = \"products.index\")]`.";
    "RORS-CONTRACT-003", "docs/05-frontend.md", "Os tipos TypeScript gerados estão desatualizados ou ausentes.",
        "Rode `rors contracts` (ou `cargo run -- contracts`) e versione os arquivos de `frontend.generated_dir`.";
    "RORS-CONTRACT-004", "docs/05-frontend.md", "Não foi possível gravar os tipos TypeScript gerados.",
        "Confira `frontend.generated_dir` (relativo à raiz, sem `.` nem `..`) e a permissão de escrita na pasta.";
    "RORS-CONTRACT-005", "docs/05-frontend.md", "Tipo não suportado por `#[derive(Contract)]` (parâmetro genérico com limite ou `const`, `flatten` num mapa ou com `skip_serializing_if`, ou um atributo do serde ainda não traduzido).",
        "Use uma struct concreta, um newtype ou um enum sem dados; o suporte aos demais casos é planejado.";
    "RORS-CONTRACT-006", "docs/08-sistema-web.md", "O `openapi.json` novo quebra a compatibilidade com o versionado (operação, parâmetro ou campo removido, ou exigência nova).",
        "Publique a mudança numa versão nova da API (`rors g api <Record> --version v2`) ou, se a quebra for intencional, rode `rors contracts --allow-breaking`.";
    "RORS-CORE-001", "docs/03-arquitetura-interna.md", "Serviço pedido com `ctx.get` sem ter sido registrado.",
        "Registre com `App::builder().provide::<dyn Porta>(Arc::new(Adaptador))` e declare `.require::<dyn Porta>()`.";
    "RORS-CORE-002", "docs/03-arquitetura-interna.md", "Serviços exigidos com `.require` não foram registrados (o boot falha).",
        "Registre cada serviço listado com `.provide(...)` em `app()`.";
    "RORS-CORE-003", "docs/10-observabilidade.md", "A versão de `App::builder().version(..)` é vazia, passa de 64 caracteres ou tem caracteres fora de letras, dígitos, `.`, `-`, `+` e `_`; a aplicação não sobe.",
        "Passe a versão do crate: `.version(env!(\"CARGO_PKG_VERSION\"))`.";
    "RORS-DB-001", "docs/04-camada-de-dados.md", "`database.url` ausente ou inválida.",
        "Defina `RORS__DATABASE__URL` (ou `[database] url` no arquivo do ambiente).";
    "RORS-DB-002", "docs/04-camada-de-dados.md", "Dialeto não suportado ou feature do banco desligada.",
        "Ative a feature `sqlite` ou `postgres` do crate `rors`, conforme a URL.";
    "RORS-DB-003", "docs/04-camada-de-dados.md", "Falha de conexão ou de consulta no banco.",
        "Confira se o banco está acessível e se o tipo de cada campo corresponde ao da coluna (o contexto mostra `tabela.coluna`).";
    "RORS-DB-004", "docs/04-camada-de-dados.md", "Duas migrations com a mesma versão.",
        "Renomeie uma delas com um carimbo novo (`rors generate migration` gera um sempre crescente).";
    "RORS-DB-005", "docs/04-camada-de-dados.md", "Identificador de migration fora do formato `AAAAMMDDhhmmss_nome`.",
        "Use 14 dígitos de data e hora válidas e um nome em snake_case.";
    "RORS-DB-006", "docs/04-camada-de-dados.md", "Rollback de migration irreversível (`drop_table`, `drop_column`, `irreversible_sql`).",
        "Escreva uma migration nova que desfaça a mudança, em vez de `db rollback`.";
    "RORS-DB-007", "docs/04-camada-de-dados.md", "Uma migration falhou e foi desfeita; as anteriores do lote ficaram aplicadas.",
        "Corrija a migration indicada e rode `rors db migrate` de novo.";
    "RORS-DB-008", "docs/04-camada-de-dados.md", "Migration aplicada no banco não existe mais no código.",
        "Restaure o arquivo da migration (ou use o binário da versão que a criou).";
    "RORS-DB-009", "docs/04-camada-de-dados.md", "Definição inválida na DSL de migrations.",
        "Corrija o identificador ou a coluna indicados (snake_case, `NOT NULL` com `default` ao alterar tabela).";
    "RORS-DB-010", "docs/04-camada-de-dados.md", "`ctx.db()` ou comando `db` numa aplicação sem `.database()`.",
        "Chame `.database()` em `App::builder()` e ative a feature do banco no `rors`.";
    "RORS-DB-011", "docs/04-camada-de-dados.md", "PostgreSQL remoto sem TLS verificado fora de `development`/`test`.",
        "Use `sslmode=verify-full` (ou `verify-ca`) na URL.";
    "RORS-DB-012", "docs/04-camada-de-dados.md", "Registro não encontrado (`404`).",
        "Esperado quando o id não existe; se não deveria acontecer, confira o id ou o filtro usado.";
    "RORS-DB-013", "docs/04-camada-de-dados.md", "Violação de unicidade sem coluna do changeset identificável (`409`).",
        "Inclua a coluna no changeset (vira erro por campo) ou trate o conflito na action.";
    "RORS-DB-014", "docs/04-camada-de-dados.md", "Chave estrangeira violada, ou exclusão de registro ainda referenciado (`409`).",
        "Crie o registro referenciado antes, ou remova as referências (ou use `on_delete`).";
    "RORS-DB-015", "docs/04-camada-de-dados.md", "Consulta com mais parâmetros do que o banco aceita.",
        "Divida a lista de `eq_any` em partes menores.";
    "RORS-DB-016", "docs/04-camada-de-dados.md", "`delete_all` numa consulta sem filtro.",
        "Acrescente um `filter`, ou use `delete_all_rows` se apagar a tabela inteira é a intenção.";
    "RORS-DB-017", "docs/04-camada-de-dados.md", "Condição com mais de 32 níveis de aninhamento.",
        "Simplifique a condição; para uma lista de valores, use `eq_any`.";
    "RORS-DB-018", "docs/04-camada-de-dados.md", "Não foi possível gravar `db/schema.rs`.",
        "Confira as permissões da pasta `db/` e rode `rors db schema`.";
    "RORS-DB-019", "docs/04-camada-de-dados.md", "`db/schema.rs` diverge do banco ou de um Record.",
        "Rode `rors db migrate` (ou `rors db schema`) e versione o arquivo.";
    "RORS-DB-020", "docs/04-camada-de-dados.md", "Provável N+1: o mesmo `SELECT` rodou `database.n_plus_one_threshold` vezes ou mais numa requisição.",
        "Carregue a associação para a lista inteira com `.with(tabela::associacao)` (docs/04 §4.9) ou busque os registros de uma vez com `eq_any`. Se a repetição é intencional, aumente `database.n_plus_one_threshold` ou use `database.n_plus_one = \"warn\"`.";
    "RORS-DB-021", "docs/04-camada-de-dados.md", "`db lint`: uma migration tem uma definição que o `db migrate` recusaria (como coluna `NOT NULL` sem valor padrão adicionada a uma tabela) ou um `m.allow(..)` sem motivo.",
        "Siga o \"como corrigir\" do relatório (por exemplo, `.nullable()` ou `.default(..)`) e dê o motivo em cada `m.allow(rors::record::Lint::<Regra>, \"motivo\")`. Os avisos (rename, drop, índice em tabela existente) não falham.";
    "RORS-DB-022", "docs/04-camada-de-dados.md", "`db drop` ou `db reset` recusado: fora de `development`/`test`, build de release, banco remoto ou `database.allow_drop` gravado em arquivo.",
        "Confira o `--env` e a `database.url`. Para apagar este banco de propósito, rode o comando uma vez com `RORS__DATABASE__ALLOW_DROP=true` (nunca grave a chave em arquivo).";
    "RORS-DB-023", "docs/04-camada-de-dados.md", "Não foi possível criar ou apagar o banco (`db create`, `db drop`).",
        "Confira se a URL aponta para um arquivo (SQLite) ou tem o nome do banco (PostgreSQL), se o usuário pode criar bancos (`CREATEDB`) e se nenhuma conexão está aberta no banco a apagar (pare o `rors server` e o worker).";
    "RORS-DB-024", "docs/04-camada-de-dados.md", "A função de seeds registrada em `.seeds(..)` devolveu erro (`db seed`, `db setup`, `db reset`).",
        "Corrija a função de seeds (a mensagem traz o erro dela). O que ela gravou antes do erro continua no banco: escreva seeds idempotentes, que podem rodar de novo.";
    "RORS-DB-025", "docs/07-cli.md", "O `db console` não abriu: o cliente do banco (`psql` ou `sqlite3`) não está no PATH, ou a URL não tem console (SQLite em memória, banco que não é SQLite nem PostgreSQL).",
        "Instale o cliente (`postgresql-client` ou `sqlite3`) na máquina; para SQLite, use um arquivo em `database.url`.";
    "RORS-DB-026", "docs/04-camada-de-dados.md", "O cursor de paginação (`?cursor=`) não veio de um `next_cursor`: está vazio, tem algo além de dígitos ou foi alterado (`422` no campo `cursor`).",
        "Repasse o `next_cursor` da página anterior sem mudá-lo; para a primeira página, não envie `cursor`.";
    "RORS-DB-027", "docs/04-camada-de-dados.md", "`cursor_page` numa consulta com `order`: a paginação por cursor segue a ordem do `id`.",
        "Tire o `order` da consulta ou, para outra ordem, use `paginate`.";
    "RORS-DB-028", "docs/04-camada-de-dados.md", "`update_all` numa consulta sem filtro.",
        "Acrescente um `filter`, ou use `update_all_rows` se alterar a tabela inteira é a intenção.";
    "RORS-DB-029", "docs/04-camada-de-dados.md", "`update_all` sem atribuições, com a mesma coluna duas vezes ou atribuindo o `id`.",
        "Passe ao menos uma atribuição (`coluna.set(v)`, `coluna.increment(n)`), cada coluna uma vez, sem o `id`.";
    "RORS-DB-030", "docs/04-camada-de-dados.md", "`upsert` sem `on_conflict`, com uma coluna da chave que o changeset não grava, ou com `update` que cita a chave ou uma coluna fora do changeset.",
        "Chame `.on_conflict(coluna)` com as colunas de um índice único, todas campos do changeset; em `.update(..)`, só campos do changeset fora da chave.";
    "RORS-DB-031", "docs/04-camada-de-dados.md", "Projeção com `group_by` ou agregação em que uma coluna solta (na projeção ou na ordem) não está no `group_by`, ou `having` ou ordem por agregação sem grupo nem agregação.",
        "Acrescente a coluna ao `group_by`, troque-a por uma agregação (`min`, `max`, `count_star`) ou tire-a da ordem.";
    "RORS-DB-032", "docs/04-camada-de-dados.md", "Consulta com `for_update` ou `skip_locked` executada no pool, fora de uma transação: a trava acabaria junto com a consulta.",
        "Abra uma transação (`db.begin()`), passe `&mut tx` à consulta e faça a alteração na mesma transação.";
    "RORS-DB-033", "docs/04-camada-de-dados.md", "Um lote de uma migration de dados falhou; só ele foi desfeito, e o cursor ficou onde estava.",
        "Corrija a causa (o erro de origem vem na mensagem) e rode `db data` de novo: a migration retoma do mesmo cursor.";
    "RORS-DB-034", "docs/04-camada-de-dados.md", "Uma migration de dados devolveu `DataStep::Next` com um cursor que não é maior que o anterior.",
        "Devolva o maior `id` processado no lote (`DataStep::Next(ultimo.id.get())`) ou `DataStep::Done` quando o lote vier vazio.";
    "RORS-DB-035", "docs/04-camada-de-dados.md", "Migration de dados gerada por `rors g data_migration` e ainda não implementada; `db data` para nela sem gravar nada.",
        "Escreva o lote no arquivo gerado em `db/data_migrations/` (devolvendo `DataStep::Next` ou `DataStep::Done`) e rode `db data` de novo.";
    "RORS-DB-036", "docs/04-camada-de-dados.md", "`cursor_page_by` numa consulta com `order`: a ordem é a da coluna do cursor e do `id`.",
        "Tire o `order` da consulta e passe a direção no `cursor_page_by` (`Sort::Asc` ou `Sort::Desc`).";
    "RORS-DB-037", "docs/07-cli.md", "`db query` recusou a consulta (não é um único `SELECT`/`WITH`, é grande demais ou passou do prazo) ou o banco não a executou.",
        "Passe uma única consulta `SELECT` ou `WITH`, sem `;` no meio; para alterar dados, use uma migration ou `db console --write`.";
    "RORS-DB-038", "docs/07-cli.md", "`db query` fora dos ambientes `development` e `test`.",
        "Rode com `--env development` (ou `test`); para consultar outro banco, use `db console`, que fora deles abre só para leitura.";
    "RORS-DB-039", "docs/10-observabilidade.md", "O plano de uma consulta do painel `/_rors` não saiu: o SQL não é um único comando de dados, passou do prazo ou o banco recusou o `EXPLAIN`.",
        "No PostgreSQL, o plano sem os valores exige a versão 16 ou mais nova (`EXPLAIN (GENERIC_PLAN)`); em versões antigas, rode `.explain(&db)` na consulta, que usa os valores.";
    "RORS-DB-040", "docs/04-camada-de-dados.md", "Uma migration esperou mais que `database.migration_lock_timeout` por um lock de tabela no PostgreSQL e foi desfeita.",
        "Outra transação segurava a tabela (uma consulta longa, uma transação esquecida aberta): rode a migration de novo, de preferência fora do pico, ou veja quem segura o lock em `pg_stat_activity`. Para esperar mais, aumente `database.migration_lock_timeout`.";
    "RORS-DB-041", "docs/04-camada-de-dados.md", "Um lote de uma migration de dados esperou mais que `database.migration_lock_timeout` por um lock no PostgreSQL; só ele foi desfeito, e o cursor ficou onde estava.",
        "Outra transação segurava as linhas ou a tabela do lote: rode `db data` de novo, que ela retoma do mesmo cursor, de preferência fora do pico (lotes menores também esperam menos). Para esperar mais, aumente `database.migration_lock_timeout`.";
    "RORS-DB-042", "docs/04-camada-de-dados.md", "Uma mudança num Record com `#[record(audited)]` rodou dentro de `audit::with_actor` com um ator acima de 255 bytes; a mudança não foi gravada.",
        "Use um identificador curto e estável como ator (ex.: `user:42`), sem dados pessoais.";
    "RORS-DB-043", "docs/04-camada-de-dados.md", "A linha da trilha de auditoria de um Record com `#[record(audited)]` não foi gravada; a mudança não vale sem ela.",
        "Crie a tabela `rors_audits` numa migration com `rors::record::create_audits_table(m)` e rode `db migrate`. Com `&mut tx`, não faça commit da transação depois do erro.";
    "RORS-DB-044", "docs/04-camada-de-dados.md", "Uma operação num Record com `#[record(tenant = \"..\")]` rodou sem um escopo de tenant; nada foi lido nem gravado.",
        "Abra o escopo com `rors::record::tenant::with_tenant(id, futuro)` na requisição ou no job. Para atravessar tenants de propósito (administração, manutenção), use `tenant::across_tenants(futuro)`.";
    "RORS-DB-045", "docs/04-camada-de-dados.md", "Uma escrita num Record com tenant pôs na coluna do tenant um valor diferente do tenant do escopo; nada foi gravado.",
        "Tire a coluna do tenant do changeset (o tenant do escopo é usado na inclusão) ou faça a escrita dentro de `tenant::with_tenant` do tenant certo.";
    "RORS-DB-046", "docs/04-camada-de-dados.md", "Aviso do `check tenant`: há Records com `#[record(tenant = \"..\")]`, mas nenhum resolvedor de tenant em `App::builder()`; as actions rodam sem escopo de tenant.",
        "Implemente `ResolveTenant` e ligue-o com `.tenant::<T>()` em `App::builder()`. Se o app abre o escopo à mão (`rors::record::tenant::with_tenant`), o aviso pode ser ignorado.";
    "RORS-DB-047", "docs/04-camada-de-dados.md", "A transação conflitou com outra simultânea e foi desfeita pelo banco: `could not serialize access` ou *deadlock* no PostgreSQL, `SQLITE_BUSY` no SQLite. A action responde `409`.",
        "Repita a operação inteira numa transação nova: `db.transaction_with_retry(Isolation::Serializable, 3, async |tx| { … })` repete sozinho. No SQLite, que grava uma transação por vez e espera até 5 s pela vez, encurte as transações de escrita longas.";
    "RORS-GEN-501", "docs/07-cli.md", "Action gerada por `rors generate action` e ainda não implementada (`501`).",
        "Implemente o corpo da action e remova o erro gerado.";
    "RORS-HOOK-001", "docs/08-sistema-web.md", "Webhook enviado a um destino sem `[outgoing_webhooks.<nome>]` na configuração: o `deliver_later` não enfileirou, ou o job `rors.DeliverWebhook` não achou o destino.",
        "Declare o destino com `RORS__OUTGOING_WEBHOOKS__<NOME>__URL` e `RORS__OUTGOING_WEBHOOKS__<NOME>__SECRET`, ou use o nome de um destino que existe.";
    "RORS-HOOK-002", "docs/08-sistema-web.md", "O host da URL do destino resolve para loopback, rede privada, link-local ou outro endereço que não é público; a entrega foi recusada sem conectar (contra SSRF).",
        "Use a URL pública de quem recebe. Para um destino interno conhecido, ou um servidor local nos testes, ligue `outgoing_webhooks.<nome>.allow_private_networks = true`; link-local e os metadados de nuvem (`169.254.169.254`) são recusados mesmo assim.";
    "RORS-HOOK-003", "docs/08-sistema-web.md", "A tentativa de entrega do webhook falhou: o host não resolveu, a conexão ou o TLS falharam, o prazo (`outgoing_webhooks.<nome>.timeout`) estourou ou quem recebe respondeu fora de 2xx (redirecionamentos não são seguidos).",
        "O job tenta de novo sozinho. Confira se quem recebe está no ar e responde 2xx, e veja o status no erro do job (`jobs failed` ou o painel `/_rors`).";
    "RORS-HOOK-004", "docs/08-sistema-web.md", "Webhook inválido: evento fora de `[a-z0-9_.-]` (até 64), destino com nome inválido ou corpo JSON acima de 32 KiB.",
        "Use um evento como `order.paid` e mande no corpo só o necessário (ids e o estado), não arquivos inteiros.";
    "RORS-HOOK-005", "docs/08-sistema-web.md", "Aviso no boot, fora de `development` e `test`: um destino de webhook enviado tem `allow_private_networks = true`, e por isso aceita loopback e redes privadas. O registro vai ao log de auditoria (`rors.audit`) com o nome do destino, sem a URL.",
        "Confirme que o destino é um serviço interno conhecido. Se não for, desligue `outgoing_webhooks.<nome>.allow_private_networks` e use a URL pública de quem recebe. Link-local e os metadados de nuvem continuam recusados de qualquer forma.";
    "RORS-I18N-001", "docs/03-arquitetura-interna.md", "I18n sem idiomas: nenhum `.ftl` em `config/locales/<idioma>/`, pasta que não é um identificador de idioma, `i18n.default_locale` sem pasta ou `i18n.query_param`/`i18n.session_key` com caracteres que pedem escape; a aplicação não sobe.",
        "Crie `config/locales/<idioma>/app.ftl` (por exemplo, `config/locales/pt-BR/app.ftl`) e use em `i18n.default_locale` um dos idiomas que existem.";
    "RORS-I18N-002", "docs/03-arquitetura-interna.md", "Arquivo `.ftl` com erro de sintaxe Fluent, ou mensagem definida duas vezes no mesmo idioma.",
        "Corrija a sintaxe no arquivo indicado (`chave = texto`, variáveis como `{ $nome }`) e deixe cada chave em um só arquivo por idioma.";
    "RORS-I18N-003", "docs/03-arquitetura-interna.md", "`ctx.i18n()` ou o extrator `Locale` sem o serviço de I18n.",
        "Chame `.i18n(rors::locales!())` em `App::builder()`.";
    "RORS-I18N-004", "docs/03-arquitetura-interna.md", "Erro de compilação do `t!` ou do `locales!`: chave que falta em algum idioma, argumento que a mensagem não usa ou que falta, ou `.ftl` inválido.",
        "Adicione a chave em todos os `config/locales/<idioma>/*.ftl` e passe exatamente as variáveis que as mensagens usam (`t!(locale, \"chave\", nome = valor)`).";
    "RORS-I18N-005", "docs/08-sistema-web.md", "`locale.remember(&session)` com a preferência de idioma na sessão desligada (`i18n.session_key` vazio).",
        "Defina `i18n.session_key` (padrão `locale`) ou deixe de chamar `remember`; `?locale=` e o `Accept-Language` continuam valendo.";
    "RORS-I18N-006", "docs/07-cli.md", "`rors check i18n`: uma chave existe num idioma e falta em outro; `Locale::text` e o `i18n.ts` caem no idioma padrão.",
        "Acrescente a chave em `config/locales/<idioma>/*.ftl` de cada idioma listado.";
    "RORS-I18N-007", "docs/07-cli.md", "`rors check i18n` (aviso): a chave não aparece entre aspas em `src/` nem em `web/src/`, nem é citada por outra mensagem.",
        "Remova a chave de todos os idiomas, ou ignore o aviso se ela é montada em tempo de execução (`locale.text(&chave, ..)`).";
    "RORS-JOB-001", "docs/16-mensageria.md", "Configuração `[jobs]` inválida (fila sem nome válido, `concurrency` ou prazos fora da faixa); a aplicação não sobe.",
        "Ajuste a chave indicada; `rors config explain jobs.<chave>` mostra a faixa aceita. `jobs.lock_timeout` precisa ser maior que `jobs.timeout`.";
    "RORS-JOB-002", "docs/16-mensageria.md", "Dois tipos com `#[derive(Job)]` usam o mesmo nome; a aplicação não sobe.",
        "Dê um nome único a um deles com `#[job(name = \"…\")]`. O nome fica gravado na tabela `rors_jobs`: não o mude com jobs pendentes.";
    "RORS-JOB-003", "docs/16-mensageria.md", "`worker`, `jobs …` ou `jobs.worker_in_server` sem o serviço de jobs.",
        "Chame `.jobs()` em `App::builder()` (depois de `.database()`) e crie a tabela com uma migration que use `rors::jobs::create_jobs_table`.";
    "RORS-JOB-004", "docs/16-mensageria.md", "Uma tentativa de job falhou: erro devolvido, pânico, prazo (`jobs.timeout`) estourado, dados ilegíveis ou nome sem job registrado.",
        "Veja o erro em `jobs failed` ou no log. O job volta à fila com espera crescente até `max_attempts`; depois, corrija e use `jobs retry <id>`.";
    "RORS-JOB-005", "docs/16-mensageria.md", "Não foi possível enfileirar o job (dados que não viram JSON ou falha do banco).",
        "Confira se o tipo serializa para JSON (sem mapas com chave não textual) e se a tabela `rors_jobs` existe (`rors db migrate`).";
    "RORS-JOB-006", "docs/16-mensageria.md", "Um job registrado tem uma expressão `cron` inválida; a aplicação não sobe.",
        "Use cinco campos (`minuto hora dia mês dia-da-semana`, em UTC) ou `@hourly`, `@daily`, `@weekly`, `@monthly`, `@yearly`. Com `#[job(cron = \"…\")]`, o erro aparece na compilação.";
    "RORS-JOB-007", "docs/16-mensageria.md", "O agendador não conseguiu ler ou gravar a tabela `rors_job_schedules`; os jobs com `cron` não foram enfileirados.",
        "Crie a tabela numa migration com `rors::jobs::create_job_schedules_table(m)` e rode `db migrate`. O agendador tenta de novo no minuto seguinte.";
    "RORS-JOB-008", "docs/16-mensageria.md", "O worker (ou `jobs run`) não começou: um job registrado tem `#[job(priority = N)]`, mas a tabela `rors_jobs` não tem a coluna `priority`.",
        "Crie uma migration com `rors::jobs::add_job_priority(m)` e rode `db migrate`; ou tire o `priority` dos jobs.";
    "RORS-JOB-009", "docs/16-mensageria.md", "Dois assinantes de eventos (`#[subscriber]`) têm o mesmo nome; a aplicação não sobe.",
        "Dê um nome único a um deles com `#[subscriber(name = \"…\")]`. O nome fica gravado nas entregas pendentes: troque-o só com a fila vazia.";
    "RORS-JOB-010", "docs/16-mensageria.md", "Um job foi enfileirado (ou um evento publicado) dentro de um escopo de tenant, mas a tabela `rors_jobs` não tem a coluna `tenant_id`; o job não foi gravado.",
        "Crie uma migration com `rors::jobs::add_job_tenant(m)` e rode `db migrate`. Sem a coluna, o job rodaria sem o tenant da requisição.";
    "RORS-JOB-011", "docs/16-mensageria.md", "`rors::jobs::discard_tenant_jobs` não apagou os jobs do tenant: o banco recusou o comando, em geral porque a tabela `rors_jobs` não tem a coluna `tenant_id`.",
        "Crie uma migration com `rors::jobs::add_job_tenant(m)` e rode `db migrate`. Sem a coluna, nenhum job foi gravado com tenant.";
    "RORS-MAIL-001", "docs/03-arquitetura-interna.md", "Configuração `[mailer]` inválida (sem `mailer.from`, entrega local ou SMTP sem TLS fora de `development`/`test`, SMTP sem servidor); a aplicação não sobe.",
        "Defina `mailer.from`. Em produção, use `mailer.delivery = \"smtp\"` com `mailer.smtp.host` e TLS (`starttls` ou `tls`), e a senha em `RORS__MAILER__SMTP__PASSWORD`. `rors config explain mailer.<chave>` detalha cada chave.";
    "RORS-MAIL-002", "docs/03-arquitetura-interna.md", "E-mail inválido: endereço malformado, quebra de linha em cabeçalho, assunto vazio ou longo, sem corpo em texto ou corpo acima do limite.",
        "Corrija o campo indicado. Endereços e assunto não aceitam quebras de linha; `with_text` é obrigatório; o corpo vai até 48 KiB e a mensagem até 50 destinatários.";
    "RORS-MAIL-003", "docs/03-arquitetura-interna.md", "O transporte não entregou o e-mail (SMTP recusou, conexão ou TLS falhou, arquivo não gravado).",
        "Confira `[mailer.smtp]` (host, porta, TLS e credenciais) e a resposta do servidor no erro. Com `deliver_later`, o job tenta de novo com espera crescente.";
    "RORS-MAIL-004", "docs/03-arquitetura-interna.md", "`ctx.mailer()` ou o job `rors.DeliverMail` sem o serviço de e-mail.",
        "Chame `.mailer()` em `App::builder()` e defina `mailer.from`.";
    "RORS-MAIL-005", "docs/03-arquitetura-interna.md", "O template do e-mail (`#[derive(MailTemplate)]`) não renderizou: o `Display` de um valor falhou ou um filtro recusou o valor.",
        "Veja a causa na mensagem; confira os valores passados ao template e os filtros usados nele.";
    "RORS-OBS-001", "docs/10-observabilidade.md", "Declaração inválida de métrica da aplicação (`Counter::new`, `Gauge::new`, `Histogram::new`): nome fora de minúsculas, dígitos e `_` ou com prefixo do framework (`rors_`, `http_`, `db_`, `tokio_`, `process_`, `jobs_`), contador sem o sufixo `_total` (ou gauge e histograma com ele), descrição vazia, longa ou com quebra de linha, rótulos inválidos, repetidos ou acima de 5, ou baldes de histograma fora de 1 a 20 limites finitos e crescentes.",
        "Corrija o `static` da métrica: num `static`, o erro aparece na compilação. Ex.: `Counter::new(\"orders_placed_total\", \"Pedidos feitos.\", [\"payment_method\"])`.";
    "RORS-OBS-002", "docs/10-observabilidade.md", "Duas métricas da aplicação com o mesmo nome; só a primeira usada aparece no `/metrics`.",
        "Dê nomes diferentes às métricas, ou use um só `static` com um rótulo a mais.";
    "RORS-OBS-003", "docs/10-observabilidade.md", "Uma métrica da aplicação passou de 1000 combinações de valores de rótulo, ou recebeu um valor acima de 128 bytes; o excedente vai para a série com os rótulos em `__other__`.",
        "Use valores de um conjunto fechado (forma de pagamento, plano), nunca ids, e-mails ou texto livre vindo do usuário.";
    "RORS-PROXY-001", "docs/11-deploy.md", "`proxy.toml` inválido, porta em uso ou caminho do socket de controle ocupado; o `rors-proxy` não sobe.",
        "Rode `rors-proxy check --config <arquivo>` e corrija a chave indicada; libere a porta de `server.http` ou apague o arquivo que ocupa `server.control`.";
    "RORS-PROXY-002", "docs/11-deploy.md", "`rors-proxy switch` recusado: o readiness do upstream novo não respondeu `200` no prazo; o tráfego continua no anterior.",
        "Confira se a release nova subiu na porta indicada (`curl http://<upstream>/ready`) e veja o motivo no log do app; aumente `--timeout` se o boot é lento.";
    "RORS-PROXY-003", "docs/11-deploy.md", "Pedido inválido ao socket de controle: app que não existe no `proxy.toml`, upstream que não é `IP:porta` ou JSON ilegível.",
        "Use o `name` de um `[[apps]]` do `proxy.toml` e um upstream como `127.0.0.1:3001`.";
    "RORS-PROXY-004", "docs/11-deploy.md", "`rors-proxy switch` recusado: não foi possível gravar `server.state`; nada foi trocado.",
        "Confira se a pasta de `server.state` existe e se o usuário do proxy pode gravar nela.";
    "RORS-PROXY-005", "docs/11-deploy.md", "Não foi possível falar com o `rors-proxy` pelo socket de controle.",
        "Confira se o `rors-proxy run` está rodando, se `--socket` aponta para `server.control` e se o seu usuário está no grupo dono do socket.";
    "RORS-PROXY-006", "docs/11-deploy.md", "A emissão ou a renovação ACME de um app falhou; o certificado em uso continua, e a nova tentativa espera `acme.check_interval`, o dobro a cada falha seguida (até 24 h).",
        "Veja o motivo no log (`journalctl -u rors-proxy`): o DNS de cada host precisa apontar para este servidor, a porta 80 precisa chegar ao proxy e o `acme.directory` precisa responder. `systemctl restart rors-proxy` tenta de novo na hora.";
    "RORS-SEC-001", "docs/09-seguranca.md", "Action que muda estado e recebe a sessão por cookie (`Session` ou `CsrfField`) está sob uma isenção de `[[security.csrf.skip]]`; a aplicação não sobe.",
        "Tire a sessão da action (autentique por `BearerToken` ou pela assinatura do webhook) ou estreite o `path` da isenção para não cobrir a rota.";
    "RORS-SEC-002", "docs/09-seguranca.md", "Requisição que muda estado vinda de outra origem foi recusada pela proteção contra CSRF (`403`).",
        "Se a origem é sua, acrescente-a em `security.csrf.trusted_origins` (`https://host[:porta]`). Webhooks e callbacks entre servidores podem ser isentos em `[[security.csrf.skip]]`, com `path` e `reason`.";
    "RORS-SEC-003", "docs/17-configuracao-e-modularidade.md", "Proteção de segurança desligada fora de `development` e `test` sem motivo registrado em arquivo; a aplicação não sobe.",
        "Religue a proteção (`security.csrf.enabled`, `security.headers.enabled` ou `security.headers.csp`) ou, por decisão revisada, escreva o motivo em `[security.allow_insecure]` (`csrf`, `headers` ou `csp`).";
    "RORS-SEC-004", "docs/09-seguranca.md", "Configuração de `[security]` inválida (isenção sem motivo, origem confiável malformada, cabeçalho inválido ou regra de limite inválida); a aplicação não sobe.",
        "Cada `[[security.csrf.skip]]` precisa de `path` iniciado por `/` e `reason` preenchido; origens confiáveis são `https://host[:porta]`, sem path; CSP, HSTS e `referrer_policy` precisam ser valores de cabeçalho válidos (sem quebras de linha); regras de limite precisam de `name` único, `limit` como `N/s|min|h|d` (N > 0), `key` com `ip`, `path` ou `header:<nome>`, e proxies como IP ou CIDR.";
    "RORS-SEC-005", "docs/09-seguranca.md", "Limite de requisições excedido (`429`).",
        "Espere os segundos de `Retry-After` antes de tentar de novo. Se o limite é baixo para o uso legítimo, ajuste `[[security.rate_limit.rules]]`; atrás de proxy, configure `security.rate_limit.trusted_proxies` para que o IP do cliente seja o real.";
    "RORS-SEC-006", "docs/09-seguranca.md", "Parâmetros de senha abaixo do mínimo da OWASP fora de `development` e `test`; a aplicação não sobe.",
        "Use pelo menos o padrão (`[security.password] memory_kib = 19456`, `iterations = 2`) ou outra combinação da OWASP (memória ≥ 7168 KiB e memória × iterações ≥ 35840). Parâmetros baixos só em `config/test.toml`, para testes rápidos.";
    "RORS-SEC-007", "docs/09-seguranca.md", "Token contra CSRF ausente ou inválido numa requisição que muda estado e traz os cookies da aplicação (`403`).",
        "Envie o valor do cookie `XSRF-TOKEN` no cabeçalho `X-XSRF-TOKEN` (o axios do Inertia faz isso sozinho) ou em `X-CSRF-Token`; num formulário HTML, inclua `CsrfField::hidden_input()`. O cookie é criado na primeira página HTML; recarregue a página se ele expirou. Webhooks entre servidores ficam em `[[security.csrf.skip]]`.";
    "RORS-SEC-008", "docs/09-seguranca.md", "Formulário `application/x-www-form-urlencoded` maior que 2 MiB numa requisição que precisa do token contra CSRF (`413`).",
        "Envie arquivos e corpos grandes como `multipart/form-data` ou JSON, com o token no cabeçalho `X-CSRF-Token`.";
    "RORS-SEC-020", "docs/09-seguranca.md", "Action de comando sem autorização (`check authz`): o corpo não aplica `authorize!(..)?;` e ela não declarou `skip_authz`.",
        "Aplique `authorize!(sua_policy(..))?;` no corpo da action; se ela não decide acesso a dados de terceiros (login, cadastro, contato), declare `#[action(POST \"/caminho\", skip_authz = \"motivo\")]`.";
    "RORS-SEC-021", "docs/09-seguranca.md", "Acesso negado por uma policy (`403`).",
        "A policy chamada por `authorize!` negou o acesso; o motivo está no log (alvo `rors.policy`). Confira quem está logado e a regra da policy.";
    "RORS-SEC-022", "docs/09-seguranca.md", "Leitura por `{id}` sem decisão de acesso (`check authz` com `security.authz.reads_by_id = \"deny\"`): a action não usa `Load<R, P>` nem `authorize!(..)?;` e não declarou `skip_authz`.",
        "Leia o registro pelo escopo da policy com `Load<Record, Policy>`, aplique `authorize!(..)?;` ou, se o registro é público, declare `#[action(GET \"/caminho/{id}\", skip_authz = \"motivo\")]`.";
    "RORS-SEC-030", "docs/09-seguranca.md", "Algoritmo depreciado no código do app (`check crypto`): SHA-1, MD5 ou AES-CBC sem MAC.",
        "Use SHA-256 ou mais para hash, HMAC-SHA-256 para MAC e um AEAD (AES-GCM, ChaCha20-Poly1305) para cifrar; se um parceiro exige o legado, escreva `// rors:allow-crypto: <motivo>` na linha.";
    "RORS-SEC-031", "docs/09-seguranca.md", "Geração de uma chave RSA ou ECDSA nova no código do app (`check crypto`): vulnerável a um computador quântico.",
        "Prefira ML-DSA (assinatura) ou ML-KEM (troca de chaves); se a interoperabilidade exige RSA ou ECDSA, escreva `// rors:allow-crypto: <motivo>` na linha.";
    "RORS-SEC-032", "docs/09-seguranca.md", "Chave privada no código do app (`check crypto`): PEM literal ou `include_str!`/`include_bytes!` de um `.key`.",
        "Tire a chave do código: leia-a de uma variável `RORS__SECAO__CHAVE` ou de `config/credentials/`, e troque a chave, que já está no histórico do Git.";
    "RORS-SQL-001", "docs/04-camada-de-dados.md", "`db/schema.rs` ausente, ilegível ou inválido (compilação do `sql!`).",
        "Rode `rors db migrate` (ou `rors db schema`); não edite o arquivo à mão.";
    "RORS-SQL-002", "docs/04-camada-de-dados.md", "SQL que o parser do `sql!` não entende.",
        "Corrija a sintaxe na posição indicada, ou use `sql!(unchecked: \"…\")` para um recurso que o parser não cobre.";
    "RORS-SQL-003", "docs/04-camada-de-dados.md", "Mais de uma instrução, ou instrução que não é `SELECT`/`INSERT`/`UPDATE`/`DELETE`.",
        "Uma instrução por `sql!` (numa transação, se precisarem ser atômicas); mudanças de schema vão em migrations.";
    "RORS-SQL-004", "docs/04-camada-de-dados.md", "Tabela ou apelido desconhecido no `sql!`.",
        "Corrija o nome (a mensagem sugere o mais próximo); para uma tabela nova, rode `rors db migrate` antes.";
    "RORS-SQL-005", "docs/04-camada-de-dados.md", "Coluna desconhecida no `sql!`.",
        "Corrija o nome (a mensagem sugere o mais próximo) ou crie a coluna numa migration e rode `rors db migrate`.";
    "RORS-SQL-006", "docs/04-camada-de-dados.md", "Parâmetro `{…}` inválido no `sql!` (vazio, sem par, dentro de string ou marcador `?`/`$n`).",
        "Escreva o valor entre chaves fora de strings (`LIKE {padrao}`); `{{` e `}}` são chaves literais.";
    "RORS-SQL-007", "docs/04-camada-de-dados.md", "Valor que não pode ser parâmetro, ou de tipo incompatível com a coluna.",
        "Use o tipo de campo da coluna (Text → String/&str, Integer/BigInt → inteiros ou Id<T>, Timestamp…).";
    "RORS-SQL-008", "docs/04-camada-de-dados.md", "O banco recusou preparar uma consulta `sql!` (`check sql`): tabela ou coluna que não existem nele, função ou tipo que ele não conhece.",
        "Aplique as migrations (`rors db migrate`) no banco conferido e ajuste o SQL ao dialeto dele; a mensagem do banco diz o que faltou.";
    "RORS-STOR-001", "docs/03-arquitetura-interna.md", "`[storage]` inválida: `service` fora de `disk`, `s3` e `memory`, `memory` fora de `development` e `test`, `root` vazia ou com `..`, pasta que o boot não consegue criar, `max_object_bytes` fora de 1 byte a 5 GiB ou `[storage.s3]` inválida (bucket, região, credenciais, endpoint, `timeout` ou `part_size`); a aplicação não sobe.",
        "Use `storage.service = \"disk\"` com `storage.root` apontando para uma pasta gravável (um volume em produção) e um `max_object_bytes` dentro da faixa. No `s3`, confira `storage.s3.bucket`, `region`, as credenciais por `RORS__STORAGE__S3__…`, o `endpoint` (`https://`, sem caminho nem usuário), o `timeout` e o `part_size`; a mensagem diz qual está errada.";
    "RORS-STOR-002", "docs/03-arquitetura-interna.md", "Chave de arquivo inválida: vazia, acima de 512 bytes, com `/` no começo ou no fim, `//`, um segmento `.` ou `..`, o prefixo reservado `.rors` ou caracteres fora de letras ASCII, dígitos, `.`, `_` e `-`.",
        "Monte a chave com `StorageKey::generate(\"avatars\")` ou com segmentos seguros (`avatars/42.png`); nunca use o nome de arquivo enviado pelo usuário como chave.";
    "RORS-STOR-003", "docs/03-arquitetura-interna.md", "Arquivo maior que `storage.max_object_bytes`: o `put` recusou antes de gravar, o `put_stream` parou no pedaço que passou do limite sem gravar nada, ou o `get` achou um arquivo acima do limite.",
        "Recuse o arquivo na action com uma mensagem ao usuário, ou aumente `storage.max_object_bytes` se o limite for baixo para o caso.";
    "RORS-STOR-004", "docs/03-arquitetura-interna.md", "O serviço de arquivos falhou ao gravar, ler, apagar ou listar (disco cheio, permissão, pasta removida, bucket que recusou), ou a listagem do `disk` passou de 1 milhão de entradas.",
        "Confira o espaço e as permissões da pasta `storage.root` (ou o bucket e as credenciais no `s3`); o erro diz a chave ou o prefixo, nunca o caminho no disco. Uma pasta enorme no `disk`: liste por prefixos menores.";
    "RORS-STOR-005", "docs/03-arquitetura-interna.md", "`ctx.storage()` chamado numa aplicação sem o serviço de arquivos.",
        "Chame `.storage()` em `App::builder()` (com `[storage]` na configuração, ou os padrões).";
    "RORS-STOR-006", "docs/03-arquitetura-interna.md", "A origem dos pedaços de `put_stream` falhou antes do fim (por exemplo, o cliente desconectou no meio do upload); nada foi gravado e o arquivo anterior continua.",
        "Peça ao cliente para reenviar; a causa fica em `Error::source` para o log, fora da mensagem.";
    "RORS-STOR-007", "docs/03-arquitetura-interna.md", "`Storage::presigned_download` pedido com um prazo fora de 1 segundo a 7 dias, o máximo da assinatura do S3 pela consulta.",
        "Use o menor prazo que funciona (minutos, para um download); para um link mais longo, sirva o arquivo pela action com `download` ou `download_range`.";
    "RORS-TLS-001", "docs/09-seguranca.md", "Certificado ou chave de `[server.tls]` ilegível, sem conteúdo PEM válido ou que não combinam; a aplicação não sobe.",
        "Confira os caminhos de `server.tls.cert` e `server.tls.key` (relativos à raiz do projeto), se a cadeia está em PEM com o certificado do servidor primeiro e se a chave é a desse certificado (PKCS#8, PKCS#1 ou SEC1).";
    "RORS-TLS-002", "docs/09-seguranca.md", "`[server.tls]` definido, mas o binário foi compilado sem HTTPS; a aplicação não sobe.",
        "Ative a feature: `rors = { version = \"…\", features = [\"tls\"] }` no `Cargo.toml`, ou remova `server.tls.cert` e `server.tls.key` para servir HTTP atrás de um proxy com TLS.";
    "RORS-TLS-003", "docs/09-seguranca.md", "Aviso no boot: a chave privada de `server.tls.key` pode ser lida por outros usuários da máquina (Unix).",
        "Restrinja ao usuário do processo: `chmod 600 <arquivo>` (num Secret do Kubernetes, `defaultMode: 0400`).";
    "RORS-TLS-004", "docs/09-seguranca.md", "Log: a recarga do certificado do HTTPS embutido (`SIGHUP`) foi recusada; o certificado em uso continua.",
        "Confira os arquivos de `server.tls.cert` e `server.tls.key` (cadeia PEM não vazia, chave do mesmo certificado) e envie o `SIGHUP` de novo (`systemctl kill --signal=HUP <unidade>`).";
    "RORS-VAL-001", "docs/04-camada-de-dados.md", "Dados inválidos (`422`), com erros por campo.",
        "Corrija os campos listados em `errors` do problem+json.";
    "RORS-VIEW-001", "docs/05-frontend.md", "Seção `[frontend]` inválida; a aplicação não sobe.",
        "Corrija a chave citada: `kind` é `none` ou `react`; `dev_server` (`http(s)://host[:porta]`) só vale em `development` e `test`; `entry` não pode ter `..`; `build_dir` é uma pasta relativa dentro da raiz do projeto, sem `.` nem `..`; `root_id` e `lang` aceitam letras, dígitos e `-`.";
    "RORS-VIEW-002", "docs/05-frontend.md", "Manifest do Vite ausente, inválido ou sem a entrada `frontend.entry`.",
        "Rode `npm run build` em `web/` (gera `<build_dir>/.vite/manifest.json`) ou, em desenvolvimento, inicie o Vite e defina `frontend.dev_server`. Confira se `frontend.entry` é a chave da entrada no manifest.";
    "RORS-VIEW-003", "docs/05-frontend.md", "Uma action devolveu `Page` com `frontend.kind = \"none\"`.",
        "Defina `[frontend] kind = \"react\"` (o `rors new` já faz isso) ou devolva `Json` numa aplicação só de API.";
    "RORS-VIEW-004", "docs/05-frontend.md", "As props de uma `Page` não viram um objeto JSON.",
        "Use uma struct com `#[derive(Serialize)]` (ou um mapa) como props: números, listas e textos soltos não são aceitos, e mapas precisam de chaves de texto.";
    "RORS-VIEW-005", "docs/05-frontend.md", "Uma `Page` tem a prop `shared`, reservada às props compartilhadas de `shared_props`.",
        "Renomeie a prop da página: com `App::builder().shared_props::<T>()`, `props.shared` é onde o `useShared` lê as props compartilhadas.";
    "RORS-VIEW-006", "docs/05-frontend.md", "O JavaScript de uma página passa do orçamento `frontend.budget.page_js`; o `rors build` falha.",
        "Reduza o que a página carrega (importe sob demanda com `import()`, troque bibliotecas grandes, tire código morto) ou, se o tamanho for intencional, aumente `[frontend.budget] page_js` no `rors.toml`. A mensagem lista cada página com o total e os maiores arquivos.";
    "RORS-WEB-001", "docs/08-sistema-web.md", "Path de action que não começa com `/`.",
        "Escreva o path a partir da raiz: `#[action(GET \"/products\")]`.";
    "RORS-WEB-002", "docs/08-sistema-web.md", "Path de action com a sintaxe antiga `:param` ou `*resto`.",
        "Use `{param}` ou `{*resto}`.";
    "RORS-WEB-003", "docs/08-sistema-web.md", "Rota reservada pelo framework (ex.: o health check).",
        "Escolha outro path ou mude `web.health_path`.";
    "RORS-WEB-004", "docs/08-sistema-web.md", "Duas actions com o mesmo método e path.",
        "Remova ou renomeie uma delas (a mensagem mostra os dois arquivos).";
    "RORS-WEB-005", "docs/08-sistema-web.md", "Duas actions com o mesmo nome de rota.",
        "Dê nomes únicos com `name = \"recurso.acao\"`.";
    "RORS-WEB-006", "docs/08-sistema-web.md", "Repetição com a mesma `Idempotency-Key` enquanto a primeira requisição ainda roda (`409`).",
        "Espere a primeira terminar e repita: a repetição recebe a resposta guardada. Se a primeira foi cortada (prazo, queda), a chave fica livre e a nova tentativa executa.";
    "RORS-WEB-007", "docs/08-sistema-web.md", "`Idempotency-Key` já usada com outro corpo (`422`).",
        "Gere uma chave nova (um UUID) para cada operação diferente; repita a mesma chave só com o mesmo corpo.";
    "RORS-WEB-008", "docs/08-sistema-web.md", "Action que exige `Idempotency-Key` recebeu a requisição sem o cabeçalho (`428`).",
        "Envie `Idempotency-Key` com um UUID novo por operação e repita a mesma chave só ao repetir a mesma requisição.";
    "RORS-WEB-009", "docs/08-sistema-web.md", "O armazenamento compartilhado da `Idempotency-Key` (`web.idempotency.store = \"database\"`) não respondeu (`503`); a action não executou.",
        "O cliente repete com a mesma chave. No servidor, confira o log (`rors.idempotency`), a conexão com o banco e se a migration com `rors::idempotency::create_idempotency_table` foi aplicada.";
    "RORS-WEB-010", "docs/08-sistema-web.md", "A assinatura do webhook recebido está ausente, malformada, não confere com o segredo da fonte ou tem o horário fora de `webhooks.<nome>.tolerance` (`401`).",
        "Quem envia assina `<t>.<corpo>` com HMAC-SHA256 e o segredo combinado, e manda `t=<segundos unix>,v1=<hex>` no cabeçalho de `webhooks.<nome>.header`. Confira o segredo dos dois lados e o relógio de quem envia; não reenvie uma entrega antiga.";
    "RORS-WEB-011", "docs/08-sistema-web.md", "Uma action recebe `Webhook<S>` de uma fonte sem `[webhooks.<nome>]` na configuração; o boot recusa (fora de uma action, a requisição é `500`).",
        "Declare a fonte com `[webhooks.<nome>]` no `rors.toml` e o segredo em `RORS__WEBHOOKS__<NOME>__SECRET`, com o mesmo `<nome>` do `WebhookSource::NAME`.";
    "RORS-WEB-012", "docs/08-sistema-web.md", "O registro das entregas de webhook já recebidas (`web.webhook_deliveries`) não respondeu em `Webhook::first_delivery` (`503`).",
        "Quem envia tenta de novo. No servidor, confira o log (`rors.webhook`), a conexão com o banco e se a migration com `rors::webhook::create_webhook_deliveries_table` foi aplicada.";
    "RORS-WEB-013", "docs/04-camada-de-dados.md", "`rors::tenant_subdomain` com `app.url` vazia ou com um IP como host: não há domínio para ler o subdomínio do tenant (`500`).",
        "Defina `app.url` com o domínio da aplicação (`RORS__APP__URL=https://loja.com`); em desenvolvimento, `http://localhost:3000` aceita `acme.localhost:3000`.";
    "RORS-WEB-400", "docs/08-sistema-web.md", "Requisição malformada (`400`).",
        "Confira o JSON, a query string e os parâmetros de path enviados.";
    "RORS-WEB-401", "docs/08-sistema-web.md", "Não autenticado (`401`).",
        "Envie as credenciais exigidas pela action.";
    "RORS-WEB-403", "docs/08-sistema-web.md", "Sem permissão (`403`).",
        "A política de acesso da action negou a operação para este usuário.";
    "RORS-WEB-404", "docs/08-sistema-web.md", "Rota ou recurso não encontrado (`404`).",
        "Confira o path com `rors routes`.";
    "RORS-WEB-406", "docs/08-sistema-web.md", "O `Accept` da requisição não aceita nenhum dos formatos da action (`406`).",
        "Inclua no `Accept` um dos formatos da rota (`text/html` ou `application/json`), ou envie `*/*`.";
    "RORS-WEB-409", "docs/08-sistema-web.md", "Conflito com o estado atual (`409`).",
        "Recarregue o recurso e tente de novo.";
    "RORS-WEB-412", "docs/08-sistema-web.md", "O `If-Match` não traz o `ETag` da versão atual do recurso (`412`).",
        "Alguém alterou o recurso depois da sua leitura: faça o `GET` de novo, use o `ETag` novo no `If-Match` e refaça a alteração sobre a versão atual.";
    "RORS-WEB-413", "docs/08-sistema-web.md", "Corpo da requisição maior que o limite da action (`413`).",
        "Envie um corpo menor. O limite padrão dos extratores é 2 MiB; a action pode declarar outro com `#[action(.., body_limit = \"10MB\")]` (até 1 GiB).";
    "RORS-WEB-415", "docs/08-sistema-web.md", "Tipo de conteúdo não suportado (`415`).",
        "Envie `Content-Type: application/json` para corpos JSON.";
    "RORS-WEB-422", "docs/08-sistema-web.md", "Corpo bem formado, mas com campos inválidos ou desconhecidos (`422`).",
        "Envie só os campos aceitos, com os tipos esperados.";
    "RORS-WEB-428", "docs/08-sistema-web.md", "A action exige `If-Match` e a requisição não o trouxe (`428`).",
        "Faça o `GET` do recurso, copie o cabeçalho `ETag` da resposta e envie-o em `If-Match` na alteração.";
    "RORS-WEB-500", "docs/08-sistema-web.md", "Erro interno (`500`); o detalhe só aparece no log em produção.",
        "Procure o `request_id` da resposta no log do servidor.";
    "RORS-WEB-503", "docs/08-sistema-web.md", "Serviço indisponível ou tempo esgotado (`503`).",
        "Tente de novo; se persistir, confira dependências (banco) e `server.request_timeout`.";
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::path::Path;

    use super::*;

    fn codes_in(dir: &Path, found: &mut BTreeSet<String>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                codes_in(&path, found);
            } else if path.extension().is_some_and(|e| e == "rs") {
                let text = std::fs::read_to_string(&path).unwrap();
                let mut rest = text.as_str();
                while let Some(at) = rest.find("RORS-") {
                    let tail = &rest[at..];
                    let code: String = tail
                        .chars()
                        .take_while(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || *c == '-')
                        .collect();
                    let parts: Vec<&str> = code.split('-').collect();
                    if parts.len() == 3 && parts[2].len() == 3 && parts[2].chars().all(|c| c.is_ascii_digit()) {
                        found.insert(code);
                    }
                    rest = &tail[5..];
                }
            }
        }
    }

    #[test]
    fn every_code_emitted_by_the_crates_is_documented() {
        let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let mut found = BTreeSet::new();
        codes_in(&crates, &mut found);
        let missing: Vec<&String> = found.iter().filter(|c| explain(c).is_none()).collect();
        assert!(missing.is_empty(), "códigos sem entrada em rors_core::errors::CATALOG: {missing:?}");
        assert!(found.len() >= 40, "a varredura encontrou poucos códigos: {found:?}");
    }

    #[test]
    fn catalog_is_sorted_unique_and_complete() {
        let codes: Vec<&str> = CATALOG.iter().map(|e| e.code).collect();
        let mut sorted = codes.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(codes, sorted, "ordem alfabética e sem repetição");
        for e in CATALOG {
            assert!(!e.summary.is_empty() && !e.fix.is_empty() && e.doc.starts_with("docs/"), "{e:?}");
        }
        assert_eq!(explain(" rors-db-012 ").map(|e| e.code), Some("RORS-DB-012"));
        assert!(explain(concat!("RORS", "-XX-999")).is_none());
    }
}
