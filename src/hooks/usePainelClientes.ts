import { useCallback, useEffect, useRef, useState } from "react";
import { useAtualizacaoAoVivo } from "@/hooks/useAtualizacaoAoVivo";
import { useSensitiveAccess } from "@/hooks/useSensitiveAccess";
import { db } from "@/lib/db";
import type { ContagemClientes, ResumoCliente } from "@/types";

/** Contagem dos filtros da lista de clientes (com a busca aplicada). */
export function useContagemClientes(busca?: string) {
  // A contagem guarda a busca do pedido que a trouxe: durante a troca de busca o `data` ainda é o
  // da busca anterior, e quem precisa do total sem busca confere `buscaDosDados`.
  const [estado, setEstado] = useState<{ data: ContagemClientes | null; busca?: string }>({ data: null });
  const pedido = useRef(0);
  const cargaVisivelPendente = useRef(false);
  // Mudança chegou durante a carga visível: o SELECT dela pode ter rodado antes do COMMIT remoto.
  const recargaPendente = useRef(false);
  const buscaAtual = useRef(busca);
  buscaAtual.current = busca;

  const carregar = useCallback(async (segundoPlano = false) => {
    const minhaBusca = buscaAtual.current;
    if (segundoPlano && cargaVisivelPendente.current) {
      recargaPendente.current = true;
      return;
    }
    const meu = ++pedido.current;
    if (!segundoPlano) cargaVisivelPendente.current = true;
    try {
      const contagem = await db.contarClientesPorFiltro(minhaBusca, segundoPlano);
      if (meu === pedido.current && minhaBusca === buscaAtual.current) setEstado({ data: contagem, busca: minhaBusca });
    } catch (err) {
      if (meu !== pedido.current || minhaBusca !== buscaAtual.current) return;
      console.error("Erro ao contar clientes:", err);
      setEstado({ data: null, busca: minhaBusca });
    } finally {
      if (meu === pedido.current && minhaBusca === buscaAtual.current) {
        cargaVisivelPendente.current = false;
        if (!segundoPlano && recargaPendente.current) {
          recargaPendente.current = false;
          void carregar(true);
        }
      }
    }
  }, []);

  useEffect(() => {
    void carregar();
    return () => {
      ++pedido.current;
      cargaVisivelPendente.current = false;
      recargaPendente.current = false;
    };
  }, [busca, carregar]);
  // "Portal ativo" depende de cliente_contatos (acesso, senha, ativo).
  useAtualizacaoAoVivo(["clientes", "equipamentos", "cliente_contatos"], () => { void carregar(true); });
  return { data: estado.data, buscaDosDados: estado.busca, recarregar: carregar };
}

/** Números do painel do cliente aberto; descarta a resposta de um cliente que já foi trocado. */
export function useResumoCliente(clienteId: number | null) {
  const { status } = useSensitiveAccess();
  const sessao = status?.unlocked
    ? `${status.active_profile_id ?? ""}:${[...(status.permissions ?? [])].sort().join(",")}`
    : null;
  const chave = JSON.stringify([clienteId, sessao]);
  const [cache, setCache] = useState<{ chave: string; resumo: ResumoCliente } | null>(null);
  const pedido = useRef(0);
  const cargaVisivelPendente = useRef(false);
  // Mudança chegou durante a carga visível: o SELECT dela pode ter rodado antes do COMMIT remoto.
  const recargaPendente = useRef(false);

  const carregar = useCallback(async (segundoPlano = false) => {
    if (clienteId == null || sessao == null) return;
    if (segundoPlano && cargaVisivelPendente.current) {
      recargaPendente.current = true;
      return;
    }
    const meu = ++pedido.current;
    if (!segundoPlano) cargaVisivelPendente.current = true;
    try {
      const resumo = await db.resumoCliente(clienteId, segundoPlano);
      if (meu === pedido.current) setCache({ chave, resumo });
    } catch (err) {
      if (meu === pedido.current) console.error("Erro ao carregar resumo do cliente:", err);
    } finally {
      if (meu === pedido.current) {
        cargaVisivelPendente.current = false;
        if (!segundoPlano && recargaPendente.current) {
          recargaPendente.current = false;
          void carregar(true);
        }
      }
    }
  }, [clienteId, sessao, chave]);

  useEffect(() => {
    setCache(null);
    void carregar();
    return () => {
      ++pedido.current;
      cargaVisivelPendente.current = false;
      recargaPendente.current = false;
    };
  }, [carregar]);

  useAtualizacaoAoVivo(["equipamentos", "clientes"], () => { void carregar(true); });
  const recarregar = useCallback(() => carregar(), [carregar]);
  return { data: cache?.chave === chave ? cache.resumo : null, recarregar };
}
