/**
 * Dados da Portaria Digital. A empresa e o perfil vêm da sessão; o backend confere os dois de novo.
 * Um hook por aba, no padrão dos hooks de domínio (data/loading/error, mutações recarregam).
 */
import { useCallback, useEffect, useRef, useState } from "react";
import { db } from "@/lib/db";
import { useSensitiveAccess } from "@/hooks/useSensitiveAccess";
import type {
  PortariaAssunto,
  PortariaAssuntoInput,
  PortariaConcorrente,
  PortariaConfig,
  PortariaConfigInput,
  PortariaContato,
  PortariaSessaoResumo,
} from "@/types";

function mensagem(cause: unknown): string {
  return cause instanceof Error ? cause.message : String(cause);
}

/** Empresa e perfil da sessão desbloqueada; `null` sem sessão (nada é lido). */
export function useSessaoPortaria() {
  const { status } = useSensitiveAccess();
  const empresaId = status?.unlocked ? status.active_empresa_id ?? null : null;
  const perfilId = status?.unlocked ? status.active_profile_id ?? null : null;
  return { empresaId, perfilId };
}

/**
 * Leitura genérica com descarte de respostas atrasadas: a última chamada vence. Recarregar em
 * silêncio (depois de uma ação) não pisca o esqueleto.
 */
function useLeitura<T>(ler: (() => Promise<T>) | null, inicial: T) {
  const [data, setData] = useState<T>(inicial);
  const [loading, setLoading] = useState(Boolean(ler));
  const [error, setError] = useState<string | null>(null);
  const pedido = useRef(0);

  const carregar = useCallback(async (opcoes?: { silencioso?: boolean }) => {
    const meu = ++pedido.current;
    if (!ler) {
      setLoading(false);
      return;
    }
    if (!opcoes?.silencioso) setLoading(true);
    try {
      const resultado = await ler();
      if (meu !== pedido.current) return;
      setData(resultado);
      setError(null);
    } catch (cause) {
      if (meu !== pedido.current) return;
      setError(mensagem(cause));
    } finally {
      if (meu === pedido.current) setLoading(false);
    }
  }, [ler]);

  useEffect(() => {
    void carregar();
  }, [carregar]);

  return { data, setData, loading, error, carregar };
}

export function usePortariaSessoes(estado: string | null, busca: string) {
  const { empresaId, perfilId } = useSessaoPortaria();
  const termo = busca.trim();
  const ler = useCallback(
    () => db.portariaListarSessoes(empresaId!, estado ?? undefined, termo || undefined),
    [empresaId, estado, termo],
  );
  const { data, loading, error, carregar } = useLeitura<PortariaSessaoResumo[]>(empresaId ? ler : null, []);

  const encerrar = useCallback(async (sessaoId: number) => {
    if (!empresaId || !perfilId) throw new Error("Acesso sensível bloqueado. Informe o PIN para continuar.");
    const resultado = await db.portariaEncerrarAtendimento(empresaId, sessaoId, perfilId);
    await carregar({ silencioso: true });
    return resultado;
  }, [carregar, empresaId, perfilId]);

  return { sessoes: data, loading, error, encerrar, recarregar: carregar };
}

export function usePortariaAssuntos() {
  const { empresaId } = useSessaoPortaria();
  const ler = useCallback(() => db.portariaListarAssuntos(empresaId!), [empresaId]);
  const { data, loading, error, carregar } = useLeitura<PortariaAssunto[]>(empresaId ? ler : null, []);

  const salvar = useCallback(async (input: Omit<PortariaAssuntoInput, "empresaId">) => {
    if (!empresaId) throw new Error("Acesso sensível bloqueado. Informe o PIN para continuar.");
    const salvo = await db.portariaSalvarAssunto({ ...input, empresaId });
    await carregar({ silencioso: true });
    return salvo;
  }, [carregar, empresaId]);

  return { assuntos: data, loading, error, salvar, recarregar: carregar };
}

export function usePortariaConcorrentes() {
  const { empresaId, perfilId } = useSessaoPortaria();
  const ler = useCallback(() => db.portariaListarConcorrentes(empresaId!), [empresaId]);
  const { data, loading, error, carregar } = useLeitura<PortariaConcorrente[]>(empresaId ? ler : null, []);

  const adicionar = useCallback(async (cnpj: string, nome: string | null, observacao: string | null) => {
    if (!empresaId || !perfilId) throw new Error("Acesso sensível bloqueado. Informe o PIN para continuar.");
    const novo = await db.portariaAdicionarConcorrente(empresaId, cnpj, nome, observacao, perfilId);
    await carregar({ silencioso: true });
    return novo;
  }, [carregar, empresaId, perfilId]);

  const remover = useCallback(async (id: number) => {
    if (!empresaId) throw new Error("Acesso sensível bloqueado. Informe o PIN para continuar.");
    await db.portariaRemoverConcorrente(empresaId, id);
    await carregar({ silencioso: true });
  }, [carregar, empresaId]);

  return { concorrentes: data, loading, error, adicionar, remover, recarregar: carregar };
}

export function usePortariaContatos(busca: string) {
  const { empresaId } = useSessaoPortaria();
  const termo = busca.trim();
  const ler = useCallback(() => db.portariaListarContatos(empresaId!, termo || undefined), [empresaId, termo]);
  const { data, loading, error, carregar } = useLeitura<PortariaContato[]>(empresaId ? ler : null, []);

  const excluir = useCallback(async (contatoId: number) => {
    if (!empresaId) throw new Error("Acesso sensível bloqueado. Informe o PIN para continuar.");
    await db.portariaExcluirContato(empresaId, contatoId);
    await carregar({ silencioso: true });
  }, [carregar, empresaId]);

  return { contatos: data, loading, error, excluir, recarregar: carregar };
}

export function usePortariaConfig() {
  const { empresaId } = useSessaoPortaria();
  const ler = useCallback(() => db.portariaObterConfig(empresaId!), [empresaId]);
  const { data, setData, loading, error, carregar } = useLeitura<PortariaConfig | null>(empresaId ? ler : null, null);

  const salvar = useCallback(async (input: Omit<PortariaConfigInput, "empresaId">) => {
    if (!empresaId) throw new Error("Acesso sensível bloqueado. Informe o PIN para continuar.");
    const salva = await db.portariaSalvarConfig({ ...input, empresaId });
    setData(salva);
    return salva;
  }, [empresaId, setData]);

  return { config: data, empresaId, loading, error, salvar, recarregar: carregar };
}
