use actix_web::{get, post, web, App, HttpResponse, HttpServer, Responder};
use serde::Deserialize;
use std::io::Read;

mod tpm;

/// Boot loader (4), boot loader commands/kernel command line (8), files the boot loader read (9),
/// and IMA (10).
const QUOTE_PCRS: [u32; 4] = [4, 8, 9, 10];

#[get("/")]
async fn hello() -> impl Responder {
    HttpResponse::Ok().body("Hello world!")
}

#[get("/file")]
async fn get_file() -> impl Responder {
    let message: String = std::fs::read_to_string("/etc/hello.html")
        .unwrap_or("Unable to open file".to_string());
    HttpResponse::Ok().body(message)
}

#[post("/echo")]
async fn echo(req_body: String) -> impl Responder {
    HttpResponse::Ok().body(req_body)
}

#[derive(Deserialize)]
struct QuoteQuery {
    /// Hex-encoded nonce from the verifier, binding the quote to this request.
    nonce: String,
}

#[get("/quote")]
async fn get_quote(query: web::Query<QuoteQuery>) -> impl Responder {
    let Some(nonce) = tpm::parse_hex(&query.nonce).filter(|n| n.len() <= tpm::MAX_NONCE_LEN) else {
        return HttpResponse::BadRequest()
            .body(format!("nonce must be hex, at most {} bytes\n", tpm::MAX_NONCE_LEN));
    };
    match web::block(move || tpm::quote(&QUOTE_PCRS, &nonce)).await {
        Ok(Ok(quote)) => HttpResponse::Ok().body(format!("{quote}\n")),
        Ok(Err(e)) => HttpResponse::InternalServerError().body(format!("quote failed: {e}\n")),
        Err(e) => HttpResponse::InternalServerError().body(format!("quote failed: {e}\n")),
    }
}

/// Prints a quote at startup. There is no verifier to supply a nonce here, so a random one is used;
/// the output shows the PCR values but does not prove freshness to anyone.
fn print_startup_quote() {
    let mut nonce = [0u8; 32];
    if let Err(e) = std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut nonce)) {
        eprintln!("unable to read a nonce: {e}");
        return;
    }
    match tpm::quote(&QUOTE_PCRS, &nonce) {
        Ok(quote) => println!("{quote}"),
        Err(e) => eprintln!("unable to get TPM quote: {e}"),
    }
}

async fn manual_hello() -> impl Responder {
    HttpResponse::Ok().body("Hey there!")
}

#[actix_web::main]
async fn main() -> std::io::Result<()> {
    print_startup_quote();
    HttpServer::new(|| {
        App::new()
            .service(hello)
            .service(echo)
            .service(get_file)
            .service(get_quote)
            .route("/hey", web::get().to(manual_hello))
    })
    .bind(("0.0.0.0", 8080))?
    .run()
    .await
}
