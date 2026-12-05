fn main() -> miette::Result<()> {
    idf_next::run(idf_next::cli::Cli::from_env())
}
