use crate::handlers::{handler_health, handler_ingest, handler_search};
use crate::parser::Request;
use crate::response::Response;
use crate::AppState;

pub fn route(req: Request, state: &AppState) -> Response {
    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/health") => handler_health(req.keep_alive),
        ("POST", "/ingest") => handler_ingest(&req.body, req.keep_alive, state),
        ("GET", "/search") => handler_search(&req.query, req.keep_alive, state),
        _ => Response::text(404, "Not Found", "not found\n", req.keep_alive, "404"),
    }
}
