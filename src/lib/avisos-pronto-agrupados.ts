import { resolveRecipient } from "@/lib/recipient-resolver";
import { montarLinkWhatsapp, telefoneParaExibir, telefoneParaWhatsapp } from "@/lib/contato-cliente";
import type { Equipamento } from "@/types";

/**
 * Um aviso de "pronto para retirada" por cliente e destinatário: só os equipamentos daquele
 * vínculo entram no texto. A chave junta empresa da sessão, cliente e telefone resolvido, então
 * dois clientes com o mesmo telefone continuam em avisos separados e nada atravessa empresas.
 */
export interface AvisoProntoAgrupado {
  chave: string;
  clienteNome: string;
  destinatarioNome: string;
  /** Telefone para exibir, ex.: (71) 99123-4567. */
  telefone: string;
  equipamentos: Equipamento[];
  texto: string;
  /** wa.me com o texto preenchido; a pessoa confere e aperta enviar. */
  link: string;
}

export interface ResultadoAgrupamento {
  avisos: AvisoProntoAgrupado[];
  /** OS em Pronto sem telefone discável: ficam de fora, com o motivo na tela. */
  semTelefone: Equipamento[];
  /** OS selecionadas que não estão em Pronto. */
  foraDePronto: number;
}

const nomeEquipamento = (eq: Equipamento) => `${eq.marca ?? ""} ${eq.modelo ?? ""}`.trim() || "Equipamento";

const brl = (valor: number) => valor.toLocaleString("pt-BR", { style: "currency", currency: "BRL" });

/** Texto do aviso agrupado: saudação, um item por equipamento e o pedido de documento. */
export function textoAvisoAgrupado(destinatario: string, equipamentos: Equipamento[]): string {
  const um = equipamentos.length === 1;
  const linhas = equipamentos.map((eq) => {
    const serie = eq.serial_number?.trim() ? ` · SN ${eq.serial_number.trim()}` : "";
    const valor = eq.valor_final && eq.valor_final > 0 ? eq.valor_final : eq.valor_orcamento && eq.valor_orcamento > 0 ? eq.valor_orcamento : null;
    return `• ${nomeEquipamento(eq)}${serie} (OS #${eq.id})${valor != null ? ` · ${brl(valor)}` : ""}`;
  });
  return [
    `Olá, ${destinatario}!`,
    "",
    um ? "Seu equipamento está *PRONTO* para retirada:" : `Seus ${equipamentos.length} equipamentos estão *PRONTOS* para retirada:`,
    ...linhas,
    "",
    "Traga documento com foto para retirada.",
  ].join("\n");
}

/** Separa as OS em Pronto por empresa + cliente + telefone resolvido (o mesmo do aviso por OS). */
export function agruparAvisosPronto(itens: Equipamento[]): ResultadoAgrupamento {
  const grupos = new Map<string, AvisoProntoAgrupado>();
  const semTelefone: Equipamento[] = [];
  let foraDePronto = 0;
  const ordenados = [...itens].sort((a, b) => (a.id ?? 0) - (b.id ?? 0));
  for (const eq of ordenados) {
    if (eq.status !== "PRONTO") {
      foraDePronto += 1;
      continue;
    }
    const destino = resolveRecipient(eq, "telefone");
    const numero = telefoneParaWhatsapp(destino.endereco);
    if (!numero) {
      semTelefone.push(eq);
      continue;
    }
    const cliente = eq.cliente_id != null ? `c${eq.cliente_id}` : `n:${(eq.cliente_nome ?? "").trim().toLowerCase()}`;
    const chave = `${eq.empresa_id ?? "sessao"}|${cliente}|${numero}`;
    const grupo = grupos.get(chave);
    if (grupo) grupo.equipamentos.push(eq);
    else grupos.set(chave, {
      chave,
      clienteNome: eq.cliente_nome?.trim() || "Cliente",
      destinatarioNome: destino.nome,
      telefone: telefoneParaExibir(numero),
      equipamentos: [eq],
      texto: "",
      link: "",
    });
  }
  const avisos = [...grupos.values()].map((grupo) => {
    const texto = textoAvisoAgrupado(grupo.destinatarioNome, grupo.equipamentos);
    const numero = telefoneParaWhatsapp(resolveRecipient(grupo.equipamentos[0], "telefone").endereco);
    return { ...grupo, texto, link: montarLinkWhatsapp(numero, texto) ?? "" };
  });
  return { avisos, semTelefone, foraDePronto };
}
