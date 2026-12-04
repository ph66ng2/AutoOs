fn main() {
    println!("cargo:rerun-if-env-changed=AUTOOS_DATABASE_URL");
    println!("cargo:rerun-if-env-changed=AUTOOS_CONFIG_ENCRYPTION_KEY");
    println!("cargo:rerun-if-changed=.env");

    let release_url = std::env::var("AUTOOS_DATABASE_URL")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .or_else(read_local_database_url);

    if let Some(database_url) = release_url {
        println!("cargo:rustc-env=COMPILE_TIME_DATABASE_URL={database_url}");
    }
    // Chave que cifra a senha SMTP e o token do Slack guardados por empresa no banco
    // (commands/segredos_empresa.rs). Não é credencial de SMTP/Slack: nenhum segredo de
    // integração vem no instalador. Fica dentro do executável, como a URL do banco. Sem ela, a
    // configuração da empresa fica indisponível no computador e vale o cofre local.
    // Em tempo de execução, a variável AUTOOS_CONFIG_ENCRYPTION_KEY tem prioridade (dev/testes).
    if let Some(chave) = std::env::var("AUTOOS_CONFIG_ENCRYPTION_KEY")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
    {
        println!("cargo:rustc-env=COMPILE_TIME_CONFIG_ENCRYPTION_KEY={chave}");
    }
    tauri_build::build()
}

fn read_local_database_url() -> Option<String> {
    let env_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(".env");
    let contents = std::fs::read_to_string(env_path).ok()?;
    contents.lines().find_map(|line| {
        let (key, value) = line.trim().split_once('=')?;
        (key == "DATABASE_URL" && !value.trim().is_empty()).then(|| value.trim().to_string())
    })
}
