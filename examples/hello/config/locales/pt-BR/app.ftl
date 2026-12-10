# Mensagens da aplicação de exemplo (ADR 0026). Chaves: <fatia>-<contexto>-<mensagem>.
home-greeting = Olá, { $name }!
home-products = { $count ->
    [0] Nenhum produto no catálogo
    [one] { $count } produto no catálogo
   *[other] { $count } produtos no catálogo
}
