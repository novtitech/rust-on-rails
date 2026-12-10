//! Cadastro de categorias. O exemplo deixa `create`, `update` e `delete` sem login nem
//! `authorize!` de propósito: o `hello check authz` os lista (ADR 0025).

use rors::prelude::*;
use serde::{Deserialize, Serialize};

use super::records::{Category, CategoryForm, CategoryId, categories};
use crate::Settings;

/// Maior termo de busca aceito em `?q=`.
const MAX_SEARCH: usize = 100;

#[derive(Debug, Deserialize)]
pub struct ListParams {
    pub page: Option<u32>,
    pub per_page: Option<u32>,
    /// Busca no nome, sem diferenciar maiúsculas.
    pub q: Option<String>,
    /// Só as filhas da categoria com este slug (filtro pela associação `parent`).
    pub parent: Option<String>,
}

/// Filtros aceitos em `GET /categories` (ADR 0180): `filter[slug]=..`,
/// `filter[slug][in]=a,b` (ADR 0186) e `filter[name][contains]=..`; qualquer outro é `400`.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CategoryFilter {
    pub slug: Option<String>,
    pub slug_in: Option<FilterList<String>>,
    pub name_contains: Option<String>,
}

/// A query de `GET /categories/feed`: o `sort` é campo da struct (ADR 0193), que mantém o
/// `deny_unknown_fields`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FeedParams {
    pub cursor: Option<String>,
    pub limit: Option<u32>,
    pub sort: Option<Sorting>,
    /// `filter[slug]=..`: os filtros também são campos da struct, com o nome da query (ADR 0194).
    #[serde(rename = "filter[slug]")]
    pub filter_slug: Option<String>,
    #[serde(rename = "filter[created_at][gte]")]
    pub filter_created_at_gte: Option<Timestamp>,
}

/// Campos aceitos no `?sort=` do feed.
const FEED_SORTABLE: &[&str] = &["id", "name", "created_at"];

#[derive(Debug, Deserialize)]
pub struct StatsParams {
    /// Só as categorias com pelo menos este número de filhas.
    pub min_children: Option<u32>,
}

/// Linha do relatório de `/categories/stats`, lida de uma consulta `sql!` (nível 3).
#[derive(Row, Debug, Serialize)]
pub struct CategoryStats {
    pub name: String,
    pub slug: String,
    pub children: i64,
}

#[derive(Debug, Deserialize)]
pub struct PageParams {
    pub page: Option<u32>,
    pub per_page: Option<u32>,
}

/// Uma categoria com a mãe: o formato da resposta é montado aqui, a partir do que o `with`
/// carregou.
#[derive(Debug, Serialize)]
pub struct CategoryWithParent {
    #[serde(flatten)]
    pub category: Category,
    pub parent: Option<Category>,
}

/// Tamanho de página configurado para o app.
fn page_size(ctx: &Ctx) -> u32 {
    u32::try_from(ctx.get::<Settings>().page_size).unwrap_or(rors::record::MAX_PAGE_SIZE)
}

/// Categorias paginadas, cada uma com a mãe: duas consultas e a contagem, qualquer que seja
/// o tamanho da página. `?fields=id,name` devolve só esses campos de cada categoria (ADR 0168),
/// `?sort=-created_at,name` ordena por esses campos (ADR 0179; padrão: `name`), e
/// `?filter[name][contains]=..` filtra pelos campos de `CategoryFilter` (ADR 0180). O `Link`
/// aponta a primeira, a anterior, a seguinte e a última página (ADR 0185).
#[action(GET "/categories", name = "categories.index")]
pub async fn list_categories(
    ctx: Ctx,
    links: PageLinks,
    Query(params): Query<ListParams>,
    fields: Fields,
    sorting: Sorting,
    Filter(filter): Filter<CategoryFilter>,
) -> Result<(PageLinks, Sparse<Paginated<CategoryWithParent>>)> {
    let mut query = Category::query();
    if let Some(slug) = filter.slug {
        query = query.filter(categories::slug.eq(slug));
    }
    if let Some(slugs) = filter.slug_in {
        query = query.filter(categories::slug.eq_any(slugs));
    }
    if let Some(term) = filter.name_contains {
        Validation::new()
            .check(
                "filter[name][contains]",
                term.chars().count() <= MAX_SEARCH,
                &format!("deve ter no máximo {MAX_SEARCH} caracteres"),
            )
            .finish()?;
        query = query.filter(categories::name.icontains(term));
    }
    for (field, sort) in sorting.check(&["name", "slug", "created_at"])? {
        query = query.order(match field {
            "name" => categories::name.by(sort),
            "slug" => categories::slug.by(sort),
            _ => categories::created_at.by(sort),
        });
    }
    if sorting.is_empty() {
        query = query.order(categories::name.asc());
    }
    if let Some(term) = params.q.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
        Validation::new()
            .check("q", term.chars().count() <= MAX_SEARCH, &format!("deve ter no máximo {MAX_SEARCH} caracteres"))
            .finish()?;
        query = query.filter(categories::name.icontains(term));
    }
    if let Some(slug) = params.parent.as_deref() {
        query = query.filter(categories::parent.has(categories::slug.eq(slug)));
    }
    let per_page = params.per_page.unwrap_or_else(|| page_size(&ctx));
    let page = query.with(categories::parent).paginate(params.page.unwrap_or(1), per_page, &ctx.db()).await?;
    let links = links.pages(page.page, page.total_pages);
    Ok((
        links,
        fields.select_items(page.map(|row| {
            let (category, parent) = row.into_parts();
            CategoryWithParent { category, parent }
        })),
    ))
}

/// Categorias por cursor, na ordem de `?sort=` (um campo de `FEED_SORTABLE`; sem ele, o `id`):
/// sem total nem `OFFSET`, e o cursor de uma ordem é `422` em outra (ADR 0193).
#[action(GET "/categories/feed", name = "categories.feed")]
pub async fn category_feed(
    ctx: Ctx,
    links: PageLinks,
    Query(params): Query<FeedParams>,
) -> Result<(PageLinks, Json<CursorPage<Category>>)> {
    let (cursor, limit) = (params.cursor.as_deref(), params.limit.unwrap_or(20).min(100));
    let sorting = params.sort.unwrap_or_default();
    let (mut query, db) = (Category::query(), ctx.db());
    if let Some(slug) = params.filter_slug {
        query = query.filter(categories::slug.eq(slug));
    }
    if let Some(since) = params.filter_created_at_gte {
        query = query.filter(categories::created_at.ge(since));
    }
    let page = match sorting.single(FEED_SORTABLE)? {
        None => query.cursor_page(cursor, limit, &db).await?,
        Some(("name", sort)) => query.cursor_page_by(categories::name, sort, cursor, limit, &db).await?,
        Some(("created_at", sort)) => query.cursor_page_by(categories::created_at, sort, cursor, limit, &db).await?,
        Some((_, sort)) => query.cursor_page_by(categories::id, sort, cursor, limit, &db).await?,
    };
    Ok((links.next(page.next_cursor.as_deref()), Json(page)))
}

/// Quantas filhas cada categoria tem: um relatório com `JOIN` e `GROUP BY` em SQL livre,
/// verificado contra `db/schema.rs` na compilação. `{min}` e `{limit}` viram parâmetros.
#[action(GET "/categories/stats", name = "categories.stats")]
pub async fn category_stats(ctx: Ctx, Query(params): Query<StatsParams>) -> Result<Json<Vec<CategoryStats>>> {
    let min = i64::from(params.min_children.unwrap_or(0));
    let limit = i64::from(page_size(&ctx));
    let rows = sql!(
        "SELECT c.name, c.slug, COUNT(s.id) AS children
           FROM categories c
           LEFT JOIN categories s ON s.parent_id = c.id
          GROUP BY c.id, c.name, c.slug
         HAVING COUNT(s.id) >= {min}
          ORDER BY children DESC, c.name
          LIMIT {limit}"
    )
    .fetch_all(&ctx.db())
    .await?;
    Ok(Json(rows))
}

#[action(GET "/categories/slug/{slug}", name = "categories.by_slug")]
pub async fn show_category_by_slug(ctx: Ctx, Path(slug): Path<String>) -> Result<Json<Category>> {
    Ok(Json(Category::find_by(categories::slug.eq(&slug), &ctx.db()).await?))
}

/// Filhas diretas da categoria, paginadas: a navegação `has_many` é uma consulta como outra
/// qualquer, e uma categoria com muitas filhas não vira uma resposta sem limite.
#[action(GET "/categories/{id}/children", name = "categories.children")]
pub async fn list_children(
    ctx: Ctx,
    Path(id): Path<CategoryId>,
    Query(params): Query<PageParams>,
) -> Result<Json<Paginated<Category>>> {
    let db = ctx.db();
    let category = Category::find(id, &db).await?;
    let per_page = params.per_page.unwrap_or_else(|| page_size(&ctx));
    let page =
        category.children().order(categories::name.asc()).paginate(params.page.unwrap_or(1), per_page, &db).await?;
    Ok(Json(page))
}

/// Uma categoria. O `Last-Modified` vem do `updated_at`: quem manda `If-Modified-Since` com essa data recebe
/// `304` sem corpo (ADR 0329).
#[action(GET "/categories/{id}", name = "categories.show")]
pub async fn show_category(ctx: Ctx, Path(id): Path<CategoryId>) -> Result<(LastModified, Json<Category>)> {
    // Da réplica, quando há uma: logo depois de criar, o mesmo cliente lê do primário (ADR 0207).
    let category = Category::find(id, ctx.db().reader()).await?;
    Ok((last_modified(&category)?, Json(category)))
}

/// A data HTTP do `updated_at`.
fn last_modified(category: &Category) -> Result<LastModified> {
    LastModified::from_unix_micros(category.updated_at.unix_micros())
        .ok_or_else(|| AppError::internal("`updated_at` fora das datas HTTP"))
}

/// Categorias criadas, no `/metrics` (métrica da aplicação, ADR 0212).
pub static CATEGORIES_CREATED: rors::metrics::Counter<0> =
    rors::metrics::Counter::new("hello_categories_created_total", "Categorias criadas.", []);

/// Tamanho dos nomes das categorias criadas, em bytes (histograma da aplicação, ADR 0213).
pub static CATEGORY_NAME_BYTES: rors::metrics::Histogram<0> = rors::metrics::Histogram::new(
    "hello_category_name_bytes",
    "Tamanho dos nomes das categorias criadas.",
    [],
    &[8.0, 32.0, 128.0],
);

#[action(POST "/categories", name = "categories.create")]
pub async fn create_category(ctx: Ctx, Json(form): Json<CategoryForm>) -> Result<Created<Category>> {
    let category = Category::create(form, &ctx.db()).await?;
    CATEGORIES_CREATED.inc([]);
    #[expect(clippy::cast_precision_loss, reason = "o nome cabe com folga nos 52 bits do f64")]
    CATEGORY_NAME_BYTES.observe([], category.name.len() as f64);
    let location = format!("/categories/{}", category.id);
    Ok(Created::new(category).at(location))
}

/// Concorrência otimista (ADR 0166): com `If-Match`, só altera a versão que o cliente leu, e a
/// resposta leva o `ETag` da nova versão. Quem guarda a data manda `If-Unmodified-Since`
/// (ADR 0330).
#[action(PUT "/categories/{id}", name = "categories.update")]
pub async fn update_category(
    ctx: Ctx,
    Path(id): Path<CategoryId>,
    if_match: IfMatch,
    if_unmodified_since: IfUnmodifiedSince,
    Json(form): Json<CategoryForm>,
) -> Result<(ETag, Json<Category>)> {
    let db = ctx.db();
    let mut category = Category::find(id, &db).await?;
    if_match.check(&ETag::of_json(&category)?)?;
    if_unmodified_since.check(&last_modified(&category)?)?;
    category.update(form, &db).await?;
    Ok((ETag::of_json(&category)?, Json(category)))
}

#[action(DELETE "/categories/{id}", name = "categories.delete")]
pub async fn delete_category(ctx: Ctx, Path(id): Path<CategoryId>) -> Result<NoContent> {
    let db = ctx.db();
    Category::find(id, &db).await?.delete(&db).await?;
    Ok(NoContent)
}
