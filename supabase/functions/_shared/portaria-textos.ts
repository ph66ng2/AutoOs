type Action = { tipo: string; flow_id?: string | null; flow_token?: string | null; destino?: string | null; protocolo?: string | null; payload?: Record<string, unknown> };

const s = (v: unknown, fallback = ""): string => typeof v === "string" ? v.trim() : fallback;

export function buildPortariaMessage(a: Action): Record<string, unknown> {
  const p = a.payload ?? {};
  const common = { messaging_product: "whatsapp", to: a.destino };
  if (["SAUDACAO_FLOW", "REENVIAR_FLOW"].includes(a.tipo)) return {
    ...common, type: "interactive", interactive: { type: "flow", body: { text: "Olá! Você está falando com a BMI Tag. Seu atendimento será realizado por um de nossos atendentes. Para direcionar a sua solicitação, pedimos que preencha uma breve identificação pelo botão abaixo." }, action: { name: "flow", parameters: { flow_message_version: "3", flow_id: a.flow_id, flow_token: a.flow_token, flow_cta: "Preencher identificação", flow_action: "navigate", flow_action_payload: { screen: "EMPRESA", data: { whatsapp_padrao: a.destino } } } } },
  };
  if (a.tipo === "LEMBRETE") return { ...common, type: "text", text: { preview_url: false, body: "Para agilizar o seu atendimento, pedimos que preencha a identificação pelo botão abaixo. Se preferir, aguarde: um de nossos atendentes responderá assim que possível." } };
  if (["CONFIRMAR_EMPRESA", "REPETIR_CONFIRMACAO"].includes(a.tipo)) {
    const nome = s(p.nome_contato, "");
    const razao = s(p.razao_social);
    const cnpj = s(p.cnpj);
    const summary = razao ? `Localizamos os seguintes dados para o CNPJ informado:\nEmpresa: ${razao}${cnpj ? `\nCNPJ: ${cnpj}` : ""}\nSituação cadastral: ${s(p.situacao, "Não informada")}` : `Recebemos os seus dados${nome ? `, ${nome}` : ""}. Podemos seguir com o atendimento?`;
    return { ...common, type: "interactive", interactive: { type: "button", body: { text: `${summary}\nContato: ${nome || "Não informado"}\nWhatsApp: ${s(p.whatsapp_contato, s(a.destino))}\nOs dados estão corretos?` }, action: { buttons: [{ type: "reply", reply: { id: "confirmo", title: "Confirmo" } }, { type: "reply", reply: { id: "corrigir", title: "Corrigir" } }] } } };
  }
  if (["MENU_ASSUNTO", "REPETIR_MENU"].includes(a.tipo)) {
    const rows = (Array.isArray(p.assuntos) ? p.assuntos : []).slice(0, 10).map((x: any) => ({ id: s(x.id).slice(0, 200), title: s(x.titulo ?? x.rotulo).slice(0, 24), ...(s(x.descricao) ? { description: s(x.descricao).slice(0, 72) } : {}) }));
    return { ...common, type: "interactive", interactive: { type: "list", body: { text: "Sobre qual assunto deseja falar?" }, action: { button: "Escolher assunto", sections: [{ title: "Assuntos", rows }] } } };
  }
  const situation = s(p.horario ?? p.situacao_horario);
  const retorno = situation === "ALMOCO" ? "13h" : "08h";
  const names = Array.isArray(p.responsaveis) ? p.responsaveis.map((v) => s(v)).filter(Boolean).join(" ou ") : s(p.responsaveis, "nossa equipe");
  const horario = situation === "DENTRO" ? "" : ` Nosso atendimento funciona de segunda a sexta, das 8h às 12h e das 13h às 17h. Retornaremos a partir das ${retorno}${retorno === "08h" ? " do próximo dia útil" : ""}.`;
  let body: string;
  if (a.tipo === "PASSAGEM") body = `Obrigado, ${s(p.nome_contato, "")} . Você será atendido por ${names}. Protocolo ${s(p.protocolo, s(a.protocolo))}.${horario}`.replace(" .", ".");
  else body = `Nosso atendimento humano funciona de segunda a sexta, das 8h às 12h e das 13h às 17h, no horário da Bahia. Retornaremos a partir das ${retorno}${retorno === "08h" ? " do próximo dia útil" : ""}.`;
  return { ...common, type: "text", text: { preview_url: false, body } };
}
