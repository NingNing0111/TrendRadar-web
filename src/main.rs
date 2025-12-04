use askama::Template;
use axum::{
    Router,
    extract::{Path, State},
    http::{StatusCode, header},
    response::{Html, IntoResponse, Response},
    routing::get,
};
use chrono::NaiveDate;
use dotenvy::dotenv;
use std::{env, path::PathBuf, sync::Arc};
use tokio::fs;

// --- 状态管理 ---

// 定义应用状态，包含需要在 handler 间共享的配置
struct AppState {
    base_dir: String,
}

// --- 数据结构 ---

struct DateEntry {
    dir_name: String,
    raw_date: NaiveDate,
}

#[derive(Template)]
#[template(path = "index.html")]
struct IndexTemplate {
    dates: Vec<DateEntry>,
}

// --- 主函数 ---

#[tokio::main]
async fn main() {
    // 1. 加载 .env 文件
    dotenv().ok();
    tracing_subscriber::fmt::init();

    // 2. 读取环境变量 (Fail Fast 原则：如果配置不存在，启动时立即报错)
    let output_dir = env::var("OUTPUT_DIR").expect("必须在 .env 中设置 OUTPUT_DIR");
    let host = env::var("SERVER_HOST").unwrap_or_else(|_| "0.0.0.0".to_string());
    let port = env::var("SERVER_PORT").unwrap_or_else(|_| "3000".to_string());
    let addr = format!("{}:{}", host, port);

    println!("配置已加载:");
    println!("  - 数据目录: {}", output_dir);
    println!("  - 监听地址: {}", addr);

    // 3. 构建共享状态 (使用 Arc 进行原子引用计数，确保多线程安全)
    let shared_state = Arc::new(AppState {
        base_dir: output_dir,
    });

    // 4. 构建路由并注入状态
    let app = Router::new()
        .route("/", get(index_handler))
        .route("/favicon.ico", get(favicon_handler))
        .route("/report/:date_folder", get(report_handler))
        .with_state(shared_state); // 将 state 注入到所有路由

    // 5. 启动服务
    let listener = tokio::net::TcpListener::bind(&addr).await.unwrap();
    axum::serve(listener, app).await.unwrap();
}

// --- Handlers ---

// 注意：这里增加了 State<Arc<AppState>> 参数来获取配置
async fn index_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let base_dir = &state.base_dir;

    let mut entries = match read_date_directories(base_dir).await {
        Ok(e) => e,
        Err(e) => {
            eprintln!("读取目录 {} 失败: {}", base_dir, e);
            return (StatusCode::INTERNAL_SERVER_ERROR, "无法读取数据目录").into_response();
        }
    };

    // 时间降序排序
    entries.sort_by(|a, b| b.raw_date.cmp(&a.raw_date));

    let template = IndexTemplate { dates: entries };
    match template.render() {
        Ok(html) => Html(html).into_response(),
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, "模板渲染失败").into_response(),
    }
}

async fn favicon_handler() -> impl IntoResponse {
    // include_bytes! 宏的路径是相对于当前 .rs 文件的
    // 因为 main.rs 在 src 下，所以我们需要用ec .. 回退到根目录找 assets
    let icon_bytes = include_bytes!("favicon.ico");
    (
        // 设置正确的 Content-Type，防止浏览器乱猜
        [(header::CONTENT_TYPE, "image/vnd.microsoft.icon")],
        // 返回字节数组
        icon_bytes.as_slice(),
    )
}

async fn report_handler(
    State(state): State<Arc<AppState>>,
    Path(date_folder): Path<String>,
) -> Response {
    // 安全检查，防止路径遍历
    if date_folder.contains("..") || date_folder.contains('/') || date_folder.contains('\\') {
        return (StatusCode::BAD_REQUEST, "非法路径请求").into_response();
    }

    // 使用配置中的 base_dir 拼接路径
    let file_path = PathBuf::from(&state.base_dir)
        .join(&date_folder)
        .join("html")
        .join("当日汇总.html");

    match fs::read_to_string(file_path).await {
        Ok(content) => (
            [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
            content,
        )
            .into_response(),
        Err(_) => (StatusCode::NOT_FOUND, "未找到当日汇总报告").into_response(),
    }
}

// --- 辅助函数 ---

async fn read_date_directories(path: &str) -> std::io::Result<Vec<DateEntry>> {
    let mut entries = Vec::new();
    // 异步读取目录
    let mut read_dir = fs::read_dir(path).await?;

    while let Ok(Some(entry)) = read_dir.next_entry().await {
        let path = entry.path();
        if path.is_dir() {
            if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                // 解析 "xxxx年xx月xx日"
                if let Ok(date) = NaiveDate::parse_from_str(name, "%Y年%m月%d日") {
                    entries.push(DateEntry {
                        dir_name: name.to_string(),
                        raw_date: date,
                    });
                }
            }
        }
    }
    Ok(entries)
}
