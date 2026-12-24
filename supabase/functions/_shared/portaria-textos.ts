type Action = { tipo: string; flow_id?: string | null; flow_token?: string | null; destino?: string | null; wa_user_id?: string | null; protocolo?: string | null; payload?: Record<string, unknown> };

const s = (v: unknown, fallback = ""): string => typeof v === "string" ? v.trim() : fallback;

function normalizarTelefoneEncaminhamento(v: unknown): string | null {
  if (typeof v !== "string") return null;
  const digits = v.replace(/\D/g, "");
  return /^\d{10,15}$/.test(digits) ? digits : null;
}

export function buildWaMeLink(
  telefone: string,
  opts: { destinoNome?: string; protocolo?: string; empresaNome?: string; nomeContato?: string },
): string {
  const saudacao = opts.destinoNome ? `Olá ${opts.destinoNome}` : "Olá";
  const partes = [saudacao];
  if (opts.protocolo) partes.push(`protocolo ${opts.protocolo}`);
  if (opts.empresaNome) partes.push(`empresa ${opts.empresaNome}`);
  else if (opts.nomeContato) partes.push(opts.nomeContato);
  return `https://wa.me/${telefone}?text=${encodeURIComponent(`${partes.join(", ")}.` )}`;
}

/** Cartão de contato nativo (WhatsApp Cloud API type: "contacts") enviado após a PASSAGEM quando o assunto tem WhatsApp configurado. */
export function buildPortariaContactMessage(a: Action): Record<string, unknown> | null {
  if (a.tipo !== "CARTAO_CONTATO") return null;
  const p = a.payload ?? {};
  const telefone = normalizarTelefoneEncaminhamento(p.whatsapp_encaminhamento_telefone);
  if (!telefone) return null;
  const fallbackResp = Array.isArray(p.responsaveis) ? s(p.responsaveis[0]) : s(p.responsaveis);
  const nome = s(p.whatsapp_encaminhamento_nome) || fallbackResp || "Atendimento";
  const firstName = nome.split(/\s+/)[0] || nome;
  const common = { messaging_product: "whatsapp", ...(a.destino ? { to: a.destino } : { recipient: a.wa_user_id }) };
  return {
    ...common,
    type: "contacts",
    contacts: [
      {
        name: { formatted_name: nome, first_name: firstName },
        phones: [{ phone: `+${telefone}`, wa_id: telefone, type: "WORK" }],
      },
    ],
  };
}

/** Primeiro nome para a saudação, limitado para caber no corpo da mensagem interativa (1024 caracteres). */
function primeiroNome(v: unknown): string {
  const nome = s(v).split(/\s+/)[0] ?? "";
  return nome.length <= 40 ? nome : "";
}

/**
 * Introdução do BMIBOT no card de assuntos. MENU_ASSUNTO chega tanto para cliente reconhecido
 * (payload com nome) quanto depois do formulário/confirmação (sem nome). REPETIR_MENU não repete a apresentação.
 */
export function textoMenuAssunto(tipo: string, p: Record<string, unknown>): string {
  if (tipo === "REPETIR_MENU") {
    return "Não consegui identificar o assunto.\n\nEscolha um dos assuntos abaixo na lista para seguirmos com o seu atendimento:";
  }
  const nome = primeiroNome(p.nome ?? p.nome_contato);
  const ola = nome ? "Olá, " + nome + "!" : "Olá!";
  return ola + " Bem-vindo(a) à BMI. Eu sou o BMIBOT, nosso assistente de atendimento.\n\nEscolha um dos assuntos abaixo para seguirmos com o seu atendimento:";
}

export function buildPortariaMessage(a: Action): Record<string, unknown> {
  const p = a.payload ?? {};
  const common = { messaging_product: "whatsapp", ...(a.destino ? { to: a.destino } : { recipient: a.wa_user_id }) };
  if (["SAUDACAO_FLOW", "REENVIAR_FLOW"].includes(a.tipo)) return {
    ...common, type: "interactive", interactive: { type: "flow", body: { text: `Olá! Bem-vindo(a) à BMI. Eu sou o BMIBOT, nosso assistente de atendimento. Para direcionar a sua solicitação, pedimos que preencha uma breve identificação pelo botão abaixo.` }, action: { name: "flow", parameters: { flow_message_version: "3", flow_id: a.flow_id, flow_token: a.flow_token, flow_cta: "Preencher identificação", flow_action: "navigate", flow_action_payload: { screen: "EMPRESA", data: a.destino ? { whatsapp_padrao: a.destino } : {} } } } },
  };
  if (a.tipo === "LEMBRETE") {
    const body = "Para agilizar o seu atendimento, pedimos que preencha uma breve identificação pelo botão abaixo. Se preferir, aguarde: um de nossos atendentes responderá assim que possível.";
    if (s(a.flow_id) && s(a.flow_token)) return {
      ...common, type: "interactive", interactive: { type: "flow", body: { text: body }, action: { name: "flow", parameters: { flow_message_version: "3", flow_id: a.flow_id, flow_token: a.flow_token, flow_cta: "Preencher identificação", flow_action: "navigate", flow_action_payload: { screen: "EMPRESA", data: a.destino ? { whatsapp_padrao: a.destino } : {} } } } },
    };
    return { ...common, type: "text", text: { preview_url: false, body: "Para agilizar o seu atendimento, pedimos que preencha a identificação pelo botão da mensagem anterior. Se preferir, aguarde: um de nossos atendentes responderá assim que possível." } };
  }
  if (["CONFIRMAR_EMPRESA", "REPETIR_CONFIRMACAO"].includes(a.tipo)) {
    const nome = s(p.nome_contato, "");
    const razao = s(p.razao_social);
    const cnpj = s(p.cnpj);
    const summary = razao ? `Localizamos os seguintes dados para o CNPJ informado:\nEmpresa: ${razao}${cnpj ? `\nCNPJ: ${cnpj}` : ""}\nSituação cadastral: ${s(p.situacao, "Não informada")}` : `Recebemos os seus dados${nome ? `, ${nome}` : ""}. Podemos seguir com o atendimento?`;
    return { ...common, type: "interactive", interactive: { type: "button", body: { text: `${summary}\nContato: ${nome || "Não informado"}\nWhatsApp: ${s(p.whatsapp_contato, s(a.destino, "Não informado"))}\nOs dados estão corretos?` }, action: { buttons: [{ type: "reply", reply: { id: "confirmo", title: "Confirmo" } }, { type: "reply", reply: { id: "corrigir", title: "Corrigir" } }] } } };
  }
  if (["MENU_ASSUNTO", "REPETIR_MENU"].includes(a.tipo)) {
    const rows = (Array.isArray(p.assuntos) ? p.assuntos : []).slice(0, 10).map((x: any) => ({ id: s(x.id).slice(0, 200), title: s(x.titulo ?? x.rotulo).slice(0, 24), ...(s(x.descricao) ? { description: s(x.descricao).slice(0, 72) } : {}) }));
    return { ...common, type: "interactive", interactive: { type: "list", body: { text: textoMenuAssunto(a.tipo, p) }, action: { button: "Escolher assunto", sections: [{ title: "Assuntos", rows }] } } };
  }
  const situation = s(p.horario ?? p.situacao_horario);
  const abertura = s(p.abertura_hoje);
  const proximaAbertura = s(p.proxima_abertura_hoje);
  const hora = (v: string) => { const [h, m] = v.split(":"); return `${Number(h)}h${m && m !== "00" ? m : ""}`; };
  const formatarFaixas = (faixas: unknown): string | null => {
    if (!Array.isArray(faixas) || !faixas.length) return null;
    const partes = faixas
      .filter((f): f is [string, string] => Array.isArray(f) && typeof f[0] === "string" && typeof f[1] === "string")
      .map(([ini, fim]) => `das ${hora(ini)} às ${hora(fim)}`);
    if (!partes.length) return null;
    return partes.length === 1 ? partes[0] : `${partes.slice(0, -1).join(", ")} e ${partes[partes.length - 1]}`;
  };
  const descreverHorario = (cfg: unknown): string | null => {
    if (!cfg || typeof cfg !== "object" || Array.isArray(cfg)) return null;
    const h = cfg as Record<string, unknown>;
    const diasNome: Array<[string, string]> = [
      ["seg", "segunda"], ["ter", "terça"], ["qua", "quarta"], ["qui", "quinta"],
      ["sex", "sexta"], ["sab", "sábado"], ["dom", "domingo"],
    ];
    // Mesma regra de portaria_situacao_horario: a chave do dia tem prioridade sobre seg_sex.
    const efetivos = diasNome.map(([chave, nome], i) => ({
      nome,
      util: i < 5,
      faixas: chave in h ? formatarFaixas(h[chave]) : (i < 5 ? formatarFaixas(h.seg_sex) : null),
    }));
    const partes: string[] = [];
    const uteis = efetivos.filter((d) => d.util);
    const comuns = uteis.filter((d) => d.faixas);
    const mesmoHorario = comuns.length > 0 && comuns.every((d) => d.faixas === comuns[0].faixas);
    const fechados = uteis.filter((d) => !d.faixas).map((d) => d.nome);
    const agruparUteis = mesmoHorario && (fechados.length === 0 ? uteis.length === 5 : comuns.length >= 3);
    if (agruparUteis) {
      partes.push(`de segunda a sexta, ${comuns[0].faixas}`);
      if (fechados.length) partes.push(`exceto ${fechados.length === 1 ? fechados[0] : `${fechados.slice(0, -1).join(", ")} e ${fechados[fechados.length - 1]}`}`);
    }
    for (const d of efetivos) {
      if (agruparUteis && d.util) continue;
      if (d.faixas) partes.push(`${d.nome}, ${d.faixas}`);
    }
    return partes.length ? partes.join("; ") : null;
  };
  const agenda = descreverHorario(p.horario_config);
  const fuso = s(p.fuso);
  const sufixoFuso = fuso === "America/Bahia" ? ", no horário da Bahia" : "";
  const retorno = situation === "ALMOCO"
    ? (proximaAbertura ? `Retornaremos a partir das ${hora(proximaAbertura)}.` : "Retornaremos logo após o intervalo.")
    : abertura ? `Retornaremos hoje, a partir das ${hora(abertura)}.`
    : "Retornaremos no início do próximo expediente.";
  const names = Array.isArray(p.responsaveis) ? p.responsaveis.map((v) => s(v)).filter(Boolean).join(" ou ") : s(p.responsaveis, "nossa equipe");
  const fraseHorario = agenda
    ? `Nosso atendimento funciona ${agenda}. ${retorno}`
    : `No momento estamos fora do horário de atendimento. ${retorno}`;
  const horario = situation === "DENTRO" ? "" : ` ${fraseHorario}`;
  let body: string;
  if (a.tipo === "PASSAGEM") {
    const protocolo = s(p.protocolo, s(a.protocolo));
    const nomeContato = s(p.nome_contato, "");
    body = `Obrigado, ${nomeContato} . Você será atendido por ${names}. Protocolo ${protocolo}.${horario}`.replace(" .", ".");
    const telEncaminhamento = normalizarTelefoneEncaminhamento(p.whatsapp_encaminhamento_telefone);
    if (telEncaminhamento) {
      const nomeDestino = s(p.whatsapp_encaminhamento_nome) || names;
      const waLink = buildWaMeLink(telEncaminhamento, {
        destinoNome: nomeDestino,
        protocolo,
        // Empresa do cliente, nunca a empresa que atende (empresa_nome pode ser o padrão dela).
        empresaNome: s(p.cliente_empresa_nome) || s(p.razao_social),
        nomeContato,
      });
      body += `\n\nPara falar direto com ${nomeDestino}, toque no link abaixo ou no cartão de contato a seguir:\n${waLink}`;
    }
  } else {
    body = agenda
      ? `Nosso atendimento humano funciona ${agenda}${sufixoFuso}. ${retorno}`
      : `No momento estamos fora do horário de atendimento humano. ${retorno}`;
  }
  return { ...common, type: "text", text: { preview_url: false, body } };
}
