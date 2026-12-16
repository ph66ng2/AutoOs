import { useCallback, useEffect, useRef, useState } from "react";
import { useAtualizacaoAoVivo } from "@/hooks/useAtualizacaoAoVivo";
import { useSensitiveAccess } from "@/hooks/useSensitiveAccess";
import { textoDoErro } from "@/hooks/useAcoesOrcamentoInsumos";
import { db } from "@/lib/db";
import type { WhatsappVendaStatus } from "@/types";

const TABELAS = ["envios_whatsapp_tentativas", "envios_whatsapp_entregas", "whatsapp_ultima_entrada",
  "orcamentos_insumos", "clientes", "cliente_contatos"];

export function useWhatsappVenda(id: number) {
  const { status: sessao } = useSensitiveAccess();
  const escopo = sessao?.unlocked ? `${sessao.active_profile_id}:${sessao.active_empresa_id}:${id}` : null;
  const atual = useRef(escopo);
  atual.current = escopo;
  const leitura = useRef(0);
  const [dados, setDados] = useState<{ escopo: string; valor: WhatsappVendaStatus | null; erro: string | null } | null>(null);
  const status = dados?.escopo === escopo ? dados?.valor : null;

  const recarregar = useCallback(async (segundoPlano = false) => {
    if (!escopo || atual.current !== escopo) return;
    const pedido = ++leitura.current;
    try {
      const valor = await db.obterWhatsappVenda(id, segundoPlano);
      if (leitura.current === pedido && atual.current === escopo) setDados({ escopo, valor, erro: null });
    } catch (causa) {
      if (leitura.current === pedido && atual.current === escopo) {
        setDados({ escopo, valor: null, erro: textoDoErro(causa) });
      }
    }
  }, [escopo, id]);

  useEffect(() => {
    void recarregar();
    return () => { leitura.current += 1; };
  }, [recarregar]);

  useAtualizacaoAoVivo(TABELAS, (mudancas) => {
    if (!mudancas.length || mudancas.some((m) => {
      if (m.tabela === "orcamentos_insumos") return m.id === id;
      if (m.tabela.startsWith("envios_whatsapp_")) return m.referencia === id;
      return true;
    })) void recarregar(true);
  });

  const janelaAte = status?.janela_ate;
  useEffect(() => {
    if (!janelaAte) return;
    const timer = window.setTimeout(() => void recarregar(true), Math.max(0, Date.parse(janelaAte) - Date.now()) + 50);
    return () => window.clearTimeout(timer);
  }, [janelaAte, recarregar]);

  async function solicitar(versao: string, texto: string, tentativaVista: number | null, confirmarIncerta: boolean) {
    if (!escopo || atual.current !== escopo) return;
    try {
      await db.solicitarWhatsappVenda(id, versao, texto, tentativaVista, confirmarIncerta);
    } finally {
      await recarregar(true);
    }
  }

  return { status, erro: dados?.escopo === escopo ? dados?.erro : null, recarregar, solicitar };
}
