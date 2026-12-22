#!/usr/bin/env node
// Portaria digital: inscreve o app na WABA do número do suporte.
// Padrão seguro: sem --executar, só valida o ambiente e mostra o que seria enviado (nenhuma chamada de rede).
//
// Uso:
//   WABA_ID=... APP_TOKEN=... node scripts/portaria-assinar-webhook.mjs            # simulação (--dry-run)
//   WABA_ID=... APP_TOKEN=... node scripts/portaria-assinar-webhook.mjs --executar # chama a Graph API
//
// Ambiente (nunca impresso): WABA_ID, APP_TOKEN ou SYSTEM_USER_TOKEN, WHATSAPP_GRAPH_VERSION (padrão v21.0).
// Só inscreve o app na WABA (POST /{waba_id}/subscribed_apps). Não configura campos no app
// (isso deve ser feito e conferido no App Dashboard > Webhooks) nem registra o número (/register).
//
// Campos que precisam ser configurados no App Dashboard:
//   messages           mensagens do cliente e respostas de Flow e botões.
//   smb_message_echoes eco do que a equipe envia pelo app WhatsApp Business; é o que faz o bot se calar.
//   account_update     ACCOUNT_OFFBOARDED desliga a portaria no banco.
// Campos que ficam de fora de propósito:
//   history            traz o histórico de conversas da coexistência; a portaria não guarda conteúdo de mensagem (LGPD).
//   smb_app_state_sync traz contatos sincronizados; o webhook os descarta sem escrita.

export const CAMPOS_OBRIGATORIOS = ["messages", "smb_message_echoes", "account_update"];
export const CAMPOS_DESCARTADOS = ["history", "smb_app_state_sync"];

export function lerAmbiente(env) {
  const erros = [];
  const wabaId = String(env.WABA_ID ?? "").trim();
  if (!/^[0-9]{5,25}$/.test(wabaId)) erros.push("WABA_ID ausente ou inválido (somente dígitos).");
  const token = String(env.APP_TOKEN ?? env.SYSTEM_USER_TOKEN ?? "").trim();
  if (token.length < 20) erros.push("APP_TOKEN ou SYSTEM_USER_TOKEN ausente ou curto demais.");
  const versao = String(env.WHATSAPP_GRAPH_VERSION ?? "v21.0").trim();
  if (!/^v[0-9]{1,2}\.[0-9]$/.test(versao)) erros.push("WHATSAPP_GRAPH_VERSION inválida (exemplo: v21.0).");
  return { erros, wabaId, token, versao };
}

export function montarPedido({ wabaId, versao }) {
  return {
    metodo: "POST",
    url: `https://graph.facebook.com/${versao}/${wabaId}/subscribed_apps`,
    corpo: {},
  };
}

export async function executar(argv, env, saida = console) {
  const executarDeVerdade = argv.includes("--executar") && !argv.includes("--dry-run");
  const { erros, wabaId, token, versao } = lerAmbiente(env);
  if (erros.length) {
    for (const erro of erros) saida.error(`Erro: ${erro}`);
    return 2;
  }
  const pedido = montarPedido({ wabaId, versao });
  saida.log(`Modo: ${executarDeVerdade ? "EXECUÇÃO" : "dry-run (nenhuma chamada será feita)"}`);
  saida.log(`${pedido.metodo} ${pedido.url}`);
  saida.log("Este pedido inscreve o app na WABA; não configura campos de webhook no app.");
  saida.log(`Campos que devem estar inscritos no App Dashboard: ${CAMPOS_OBRIGATORIOS.join(",")}`);
  saida.log(`Campos fora de propósito: ${CAMPOS_DESCARTADOS.join(", ")}`);
  if (!executarDeVerdade) {
    saida.log("Para assinar de verdade, repita o comando com --executar.");
    return 0;
  }
  try {
    const resposta = await fetch(pedido.url, {
      method: pedido.metodo,
      headers: { authorization: `Bearer ${token}`, "content-type": "application/json" },
      body: JSON.stringify(pedido.corpo),
    });
    const texto = await resposta.text();
    let json = null;
    try { json = JSON.parse(texto); } catch { /* resposta fora do formato esperado */ }
    if (!resposta.ok || json?.success !== true) {
      const detalhe = json?.error?.message ? String(json.error.message).replace(token, "[token]").slice(0, 200) : `HTTP ${resposta.status}`;
      saida.error(`A Meta recusou a assinatura: ${detalhe}`);
      return 1;
    }
    saida.log("Inscrição na WABA concluída. Confira com GET /{waba_id}/subscribed_apps e verifique os campos no App Dashboard.");
    return 0;
  } catch {
    saida.error("Falha de rede ao chamar a Graph API. Nada foi confirmado; confira com GET /{waba_id}/subscribed_apps.");
    return 1;
  }
}

import { pathToFileURL } from "node:url";
if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  process.exitCode = await executar(process.argv.slice(2), process.env);
}
