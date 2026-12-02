import { useCallback, useEffect, useRef, useState } from "react";
import { argSegundoPlano } from "@/lib/ao-vivo";
import { useAtualizacaoAoVivo } from "@/hooks/useAtualizacaoAoVivo";
import { db } from "@/lib/db";

type Leitura<T> = (silencioso: boolean) => Promise<T>;

function usePaginaDoHistorico<T>(ler: Leitura<T>) {
  const [resultado, setResultado] = useState<{ leitura: Leitura<T>; dados: T | null; loading: boolean; error: string | null }>();
  const leituraAtual = useRef(ler);
  leituraAtual.current = ler;
  const pedido = useRef(0);
  const cargaVisivelPendente = useRef(false);
  const recargaPendente = useRef(false);

  const carregar = useCallback(async ({ silencioso = false } = {}) => {
    if (ler !== leituraAtual.current) return;
    if (silencioso && cargaVisivelPendente.current) {
      recargaPendente.current = true;
      return;
    }
    const meu = ++pedido.current;
    const vale = () => meu === pedido.current && leituraAtual.current === ler;
    if (!silencioso) {
      cargaVisivelPendente.current = true;
      setResultado({ leitura: ler, dados: null, loading: true, error: null });
    }
    try {
      const dados = await ler(silencioso);
      if (vale()) setResultado({ leitura: ler, dados, loading: false, error: null });
    } catch (e) {
      if (vale() && !silencioso) {
        setResultado({ leitura: ler, dados: null, loading: false, error: e instanceof Error ? e.message : String(e) });
      }
    } finally {
      if (vale() && !silencioso) {
        cargaVisivelPendente.current = false;
        if (recargaPendente.current) {
          recargaPendente.current = false;
          void carregar({ silencioso: true });
        }
      }
    }
  }, [ler]);

  useEffect(() => {
    void carregar();
    return () => {
      ++pedido.current;
      cargaVisivelPendente.current = false;
      recargaPendente.current = false;
    };
  }, [carregar]);

  useAtualizacaoAoVivo(["equipamentos", "clientes"], () => void carregar({ silencioso: true }));

  const atual = resultado?.leitura === ler ? resultado : null;
  return {
    dados: atual?.dados ?? null,
    loading: atual?.loading ?? true,
    error: atual?.error ?? null,
    recarregar: carregar,
  };
}

export function useHistoricoEquipamentosCliente(clienteId: number | null, pagina: number, busca: string) {
  return usePaginaDoHistorico(useCallback(async (silencioso: boolean) => {
    if (clienteId == null) throw new Error("Cliente não encontrado.");
    return db.listarHistoricoEquipamentosCliente(clienteId, pagina, busca, ...argSegundoPlano(silencioso));
  }, [clienteId, pagina, busca]));
}

export function usePassagensHistoricoCliente(clienteId: number, chave: string, pagina: number) {
  return usePaginaDoHistorico(useCallback((silencioso: boolean) => {
    return db.listarPassagensHistoricoCliente(clienteId, chave, pagina, ...argSegundoPlano(silencioso));
  }, [clienteId, chave, pagina]));
}
