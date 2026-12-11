# Corpus do teste de paridade entre o `t!` do servidor e o `i18n.ts` (ADR 0047).
-brand = Loja { $case ->
    [upper] RORS
   *[lower] rors
}
    .short = R
greeting = Hello, { $name }!
items = { $count ->
    [0] No items
    [one] { $count } item
   *[other] { $count } items
}
place = { NUMBER($n, type: "ordinal") ->
    [one] { $n }st
    [two] { $n }nd
    [few] { $n }rd
   *[other] { $n }th
}
price = Total: { NUMBER($amount, minimumFractionDigits: 2) }
literal = { "quote \" and \\ backslash" } { "é\U01F600" } { 3.50 } { -7 }
pronoun = { $gender ->
    [female] she
    [male] he
   *[other] they
} said hi
brand-upper = { -brand(case: "upper") } / { -brand }
reference = { greeting } { items }
button = Save
    .title = Save { $what } now
uses-attribute = [{ button.title }]
multiline =
    First line
    second line { $name }
      indented
nested = { { $name } }
missing-ref = { nope } { -nope }
only-default = Only in English
