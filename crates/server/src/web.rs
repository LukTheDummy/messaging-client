use axum::response::Html;

const INDEX_HTML: &str = include_str!("../static/index.html");
const ADMIN_HTML: &str = include_str!("../static/admin.html");

pub async fn index() -> Html<&'static str> {
    Html(INDEX_HTML)
}

pub async fn admin_dashboard() -> Html<&'static str> {
    Html(ADMIN_HTML)
}
