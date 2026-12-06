#[path = "build/ginger_build.rs"]
mod ginger_build;

fn main() {
    ginger_build::stamp_package();
}
