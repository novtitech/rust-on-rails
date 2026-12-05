# Segurança

Vale para toda sessão. Referências: [OWASP ASVS 5.0](https://github.com/OWASP/ASVS/tree/master/5.0/en), [OWASP Top 10:2025](https://top10.owasp.org/2025), [docs/09-seguranca.md](../../docs/09-seguranca.md), [SECURITY.md](../../SECURITY.md).

## Segredos e dados

- Nunca leia, exiba, registre em log ou commite `.env`, `config/credentials/**`, chaves (`*.key`, `*.pem`) ou tokens. Configuração sensível entra por variável de ambiente `RORS__SECAO__CHAVE`.
- Logs e respostas de erro não contêm segredos, tokens, senhas, dados pessoais nem detalhes internos (stack, SQL, paths) em produção [A09, ASVS V16].
- Dados de teste são fictícios.

## Entradas externas (requisição, arquivos, env, CLI)

- Toda entrada é não confiável: valide tipo, tamanho e formato na fronteira; corpos JSON com `deny_unknown_fields` (sem *mass assignment*) [ASVS V2].
- Nada de concatenar entrada em SQL, comandos de shell, HTML ou paths. Use parâmetros, APIs tipadas e escaping do template [A05].
- Caminhos de arquivo vindos de fora são normalizados e confinados à raiz permitida (sem `..`) [ASVS V5].
- Limites explícitos: tamanho de corpo, timeouts, paginação máxima, profundidade de recursão. Entrada maliciosa não pode causar pânico, alocação ilimitada ou laço infinito (DoS) [A10].

## Padrões inseguros (proibidos como padrão)

- CORS `*` com credenciais, cookies sem `Secure`/`HttpOnly`/`SameSite`, CSRF desligado, TLS opcional em produção, credenciais padrão, modo debug em produção, fallback que "falha aberto" quando a config está ausente [A02, insecure-defaults].

## Criptografia

- Nunca implemente primitivas criptográficas. Use crates auditadas (RustCrypto, `rustls`, `aws-lc-rs`) e o futuro módulo `rors-crypto` (perfis com PQC NIST: ML-KEM, ML-DSA, SLH-DSA) [A04, ASVS V11].
- Comparação de segredos em tempo constante; aleatoriedade com CSPRNG; senhas com Argon2id.

## Autorização

- Negar por padrão: toda action que altera estado ou lê dados de terceiros declara a política de acesso (quando o módulo de auth existir). Verifique o dono do recurso, não só o login [A01].

## Ao encontrar um problema

- Vulnerabilidade em código já publicado: não abra issue nem PR público com detalhes; siga o [SECURITY.md](../../SECURITY.md).
- Na dúvida, peça revisão ao agente `auditor-seguranca`.
