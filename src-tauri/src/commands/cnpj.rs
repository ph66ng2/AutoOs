use super::documento::{cnpj_valido, documento_normalizado, tem_letras};
use reqwest::{Client, StatusCode};
use serde_json::Value;
use std::time::Duration;
use tracing::{error, info, instrument, warn};

const BRASIL_API_CNPJ_URL: &str = "https://brasilapi.com.br/api/cnpj/v1";
const CNPJ_WS_CNPJ_URL: &str = "https://publica.cnpj.ws/cnpj";
const TIMEOUT_SECONDS: u64 = 8;

fn lookup_error(code: &str, message: impl AsRef<str>) -> String {
    format!("CNPJ_LOOKUP|{}|{}", code, message.as_ref())
}

/// As fontes públicas ainda não conhecem todo CNPJ alfanumérico: 400, 404 e 422 para um CNPJ que já
/// passou pelos DVs querem dizer "não sei consultar", não "inválido".
fn recusa_do_formato_novo(status: StatusCode, com_letras: bool) -> bool {
    com_letras
        && matches!(
            status,
            StatusCode::BAD_REQUEST | StatusCode::NOT_FOUND | StatusCode::UNPROCESSABLE_ENTITY
        )
}

/// Quando tentar a CNPJ.ws: limite da BrasilAPI ou CNPJ com letras que ela não reconhece.
fn usar_alternativa(status: StatusCode, com_letras: bool) -> bool {
    status == StatusCode::TOO_MANY_REQUESTS || recusa_do_formato_novo(status, com_letras)
}

fn map_status(status: StatusCode, com_letras: bool) -> String {
    if recusa_do_formato_novo(status, com_letras) {
        return lookup_error(
            "unsupported",
            "A consulta pública ainda não reconhece este CNPJ com letras. Preencha os dados manualmente.",
        );
    }
    match status {
        StatusCode::BAD_REQUEST => {
            lookup_error("invalid", "O CNPJ informado foi rejeitado pela consulta.")
        }
        StatusCode::NOT_FOUND => {
            lookup_error("not_found", "CNPJ não encontrado na base consultada.")
        }
        StatusCode::TOO_MANY_REQUESTS => lookup_error(
            "rate_limited",
            "O limite de consultas foi atingido. Tente novamente mais tarde.",
        ),
        _ => lookup_error(
            "unavailable",
            "O serviço de consulta está indisponível no momento.",
        ),
    }
}

async fn consultar_cnpj_ws(client: &Client, cnpj: &str) -> Result<Value, String> {
    let response = client
        .get(format!("{}/{}", CNPJ_WS_CNPJ_URL, cnpj))
        .header("Accept", "application/json")
        .send()
        .await
        .map_err(|error| {
            if error.is_timeout() {
                warn!(%error, "Fallback CNPJ.ws expirou");
                lookup_error(
                    "timeout",
                    "A consulta alternativa demorou mais que o esperado.",
                )
            } else {
                error!(%error, "Falha de rede no fallback CNPJ.ws");
                lookup_error(
                    "offline",
                    "Não foi possível conectar à consulta alternativa.",
                )
            }
        })?;

    let status = response.status();
    let com_letras = tem_letras(cnpj);
    if !status.is_success() {
        let body = response.text().await.unwrap_or_default();
        warn!(%status, body = %body.chars().take(300).collect::<String>(), "CNPJ.ws recusou consulta de CNPJ");
        return Err(map_status(status, com_letras));
    }

    response.json::<Value>().await.map_err(|error| {
        error!(%error, "Resposta inválida do fallback CNPJ.ws");
        lookup_error(
            "unavailable",
            "A resposta da consulta alternativa não pôde ser interpretada.",
        )
    })
}

/// Consulta dados públicos de um CNPJ no processo nativo, fora das restrições CSP/CORS do WebView.
#[tauri::command]
#[instrument(skip_all, fields(cnpj_final = %cnpj.chars().rev().take(2).collect::<String>().chars().rev().collect::<String>()))]
pub async fn consultar_cnpj(cnpj: String) -> Result<Value, String> {
    let cnpj = documento_normalizado(&cnpj);
    if !cnpj_valido(&cnpj) {
        return Err(lookup_error(
            "invalid",
            "Informe um CNPJ válido, de 14 posições, para consultar.",
        ));
    }
    let com_letras = tem_letras(&cnpj);

    let client = Client::builder()
        .timeout(Duration::from_secs(TIMEOUT_SECONDS))
        .build()
        .map_err(|error| {
            error!(%error, "Não foi possível criar cliente HTTP para consulta de CNPJ");
            lookup_error(
                "unavailable",
                "Não foi possível preparar a consulta de CNPJ.",
            )
        })?;

    let response = client
        .get(format!("{}/{}", BRASIL_API_CNPJ_URL, cnpj))
        .header("Accept", "application/json")
        .send()
        .await
        .map_err(|error| {
            if error.is_timeout() {
                warn!(%error, "Consulta de CNPJ expirou");
                lookup_error("timeout", "A consulta demorou mais que o esperado.")
            } else {
                error!(%error, "Falha de rede ao consultar CNPJ");
                lookup_error("offline", "Não foi possível conectar à consulta.")
            }
        })?;

    let status = response.status();
    if usar_alternativa(status, com_letras) {
        warn!(%status, "BrasilAPI não atendeu a consulta; tentando fallback CNPJ.ws");
        let payload = consultar_cnpj_ws(&client, &cnpj).await?;
        info!("Consulta de CNPJ concluída via fallback CNPJ.ws");
        return Ok(payload);
    }

    if !status.is_success() {
        let body = response.text().await.unwrap_or_default();
        warn!(%status, body = %body.chars().take(300).collect::<String>(), "BrasilAPI recusou consulta de CNPJ");
        return Err(map_status(status, com_letras));
    }

    let payload = response.json::<Value>().await.map_err(|error| {
        error!(%error, "Resposta inválida da BrasilAPI para CNPJ");
        lookup_error(
            "unavailable",
            "A resposta da consulta não pôde ser interpretada.",
        )
    })?;

    info!("Consulta de CNPJ concluída");
    Ok(payload)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cnpj_com_letras_recusado_tenta_a_alternativa_e_explica() {
        for status in [StatusCode::BAD_REQUEST, StatusCode::NOT_FOUND, StatusCode::UNPROCESSABLE_ENTITY] {
            assert!(usar_alternativa(status, true));
            assert!(map_status(status, true).starts_with("CNPJ_LOOKUP|unsupported|"));
        }
        assert!(map_status(StatusCode::BAD_GATEWAY, true).starts_with("CNPJ_LOOKUP|unavailable|"));
    }

    #[test]
    fn cnpj_numerico_continua_como_antes() {
        assert!(usar_alternativa(StatusCode::TOO_MANY_REQUESTS, false));
        assert!(!usar_alternativa(StatusCode::NOT_FOUND, false));
        assert!(map_status(StatusCode::BAD_REQUEST, false).starts_with("CNPJ_LOOKUP|invalid|"));
        assert!(map_status(StatusCode::NOT_FOUND, false).starts_with("CNPJ_LOOKUP|not_found|"));
    }

    #[test]
    fn cnpj_invalido_nao_chega_a_rede() {
        let erro = tauri::async_runtime::block_on(consultar_cnpj("00.000.000/E08G-13".into())).unwrap_err();
        assert!(erro.starts_with("CNPJ_LOOKUP|invalid|"), "{erro}");
    }
}
