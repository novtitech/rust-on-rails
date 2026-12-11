-brand = Loja
greeting = Olá, { $name }!
items = { $count ->
    [0] Nenhum item
    [one] { $count } item
   *[other] { $count } itens
}
place = { $n }º
price = Total: R$ { NUMBER($amount, minimumFractionDigits: 2) }
pronoun = { $gender ->
    [female] ela
   *[other] elu
} disse oi
brand-upper = { -brand }
reference = { greeting } / { items }
button = Salvar
    .title = Salvar { $what } agora
uses-attribute = [{ button.title }]
