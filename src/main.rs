mod model;
mod ollama;
mod process;

#[tokio::main]
async fn main() {
    let app = process::router();
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], 3000));

    println!("coKampta prototype listening on http://{addr}");
    axum::serve(tokio::net::TcpListener::bind(addr).await.unwrap(), app)
        .await
        .unwrap();
}
