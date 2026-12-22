/**
 * Dados da Portaria Digital. A empresa e o perfil vêm da sessão; o backend confere os dois de novo.
 * Um hook por aba, no padrão dos hooks de domínio (data/loading/error, mutações recarregam).
 */
import { useCallback, useEffect, useRef, useState } from "react";
import { db } from "@/lib/db";
import { useSensitiveAccess } from "@/hooks/useSensitiveAccess";
import { useAtualizacaoAoVivo } from "@/hooks/useAtualizacaoAoVivo";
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

interface OpcoesLeitura {
  /** Sem esqueleto (depois de uma ação ou numa recarga ao vivo). */
  silencioso?: boolean;
  /** Recarga ao vivo/foco: não renova a sessão e uma falha mantém os dados na tela. */
  segundoPlano?: boolean;
}

/**
 * Leitura genérica com descarte de respostas atrasadas: a última chamada vence. Recarregar em
 * silêncio (depois de uma ação) não pisca o esqueleto.
 */
function useLeitura<T>(ler: ((segundoPlano: boolean) => Promise<T>) | null, inicial: T) {
  const [data, setData] = useState<T>(inicial);
  const [loading, setLoading] = useState(Boolean(ler));
  const [error, setError] = useState<string | null>(null);
  const pedido = useRef(0);

  const carregar = useCallback(async (opcoes?: OpcoesLeitura) => {
    const meu = ++pedido.current;
    if (!ler) {
      setLoading(false);
      return;
    }
    const segundoPlano = Boolean(opcoes?.segundoPlano);
    if (!opcoes?.silencioso && !segundoPlano) setLoading(true);
    try {
      const resultado = await ler(segundoPlano);
      if (meu !== pedido.current) return;
      setData(resultado);
      setError(null);
    } catch (cause) {
      if (meu !== pedido.current) return;
      // Recarga automática que falhou (sessão bloqueada, rede): a lista fica como estava.
      if (!segundoPlano) setError(mensagem(cause));
    } finally {
      if (meu === pedido.current) setLoading(false);
    }
  }, [ler]);

  useEffect(() => {
    void carregar();
  }, [carregar]);

  return { data, setData, loading, error, carregar };
}

/** Atendimentos e contatos mudam por fora (webhook, motor, eco da equipe, outro computador). */
const TABELAS_AO_VIVO = ["portaria_sessoes", "portaria_contatos"];

function useRecargaAoVivo(ativo: boolean, carregar: (opcoes?: OpcoesLeitura) => Promise<void>) {
  useAtualizacaoAoVivo(TABELAS_AO_VIVO, () => {
    if (ativo) void carregar({ silencioso: true, segundoPlano: true });
  });
}

/** Atendimentos por página; o hook pede um a mais para saber se há outra página. */
export const PAGINA_SESSOES = 100;

export function usePortariaSessoes(estado: string | null, busca: string) {
  const { empresaId, perfilId } = useSessaoPortaria();
  const termo = busca.trim();
  const [sessoes, setSessoes] = useState<PortariaSessaoResumo[]>([]);
  const [temMais, setTemMais] = useState(false);
  const [loading, setLoading] = useState(Boolean(empresaId));
  const [carregandoMais, setCarregandoMais] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const pedido = useRef(0);
  const carregadas = useRef(0);

  const lerPagina = useCallback(
    (offset: number, segundoPlano: boolean) => segundoPlano
      ? db.portariaListarSessoes(empresaId!, estado ?? undefined, termo || undefined, PAGINA_SESSOES + 1, offset, true)
      : db.portariaListarSessoes(empresaId!, estado ?? undefined, termo || undefined, PAGINA_SESSOES + 1, offset),
    [empresaId, estado, termo],
  );

  /**
   * Recarga normal (abertura, filtro, botão Recarregar) volta à primeira página. Recarga silenciosa
   * (depois de uma ação ou ao vivo) relê as páginas já abertas, para a lista não encolher.
   */
  const carregar = useCallback(async (opcoes?: OpcoesLeitura) => {
    const meu = ++pedido.current;
    if (!empresaId) {
      setLoading(false);
      return;
    }
    const segundoPlano = Boolean(opcoes?.segundoPlano);
    const manterPaginas = Boolean(opcoes?.silencioso) || segundoPlano;
    const ate = manterPaginas ? Math.max(PAGINA_SESSOES, carregadas.current) : PAGINA_SESSOES;
    if (!manterPaginas) setLoading(true);
    try {
      const lidas: PortariaSessaoResumo[] = [];
      let mais = false;
      for (let offset = 0; offset < ate; offset += PAGINA_SESSOES) {
        const pagina = await lerPagina(offset, segundoPlano);
        if (meu !== pedido.current) return;
        lidas.push(...pagina.slice(0, PAGINA_SESSOES));
        mais = pagina.length > PAGINA_SESSOES;
        if (!mais) break;
      }
      carregadas.current = lidas.length;
      setSessoes(lidas);
      setTemMais(mais);
      setError(null);
    } catch (cause) {
      if (meu !== pedido.current) return;
      // Recarga automática que falhou (sessão bloqueada, rede): a lista fica como estava.
      if (!segundoPlano) setError(mensagem(cause));
    } finally {
      if (meu === pedido.current) {
        setLoading(false);
        setCarregandoMais(false);
      }
    }
  }, [empresaId, lerPagina]);

  useEffect(() => {
    void carregar();
  }, [carregar]);
  useRecargaAoVivo(Boolean(empresaId), carregar);

  /** Próxima página. Uma recarga que começar no meio vence e descarta esta resposta. */
  const carregarMais = useCallback(async () => {
    if (!empresaId) return;
    const meu = ++pedido.current;
    setCarregandoMais(true);
    try {
      const pagina = await lerPagina(carregadas.current, false);
      if (meu !== pedido.current) return;
      const novas = pagina.slice(0, PAGINA_SESSOES);
      // O deslocamento conta posições no banco, não linhas na tela.
      carregadas.current += novas.length;
      setSessoes((atuais) => {
        // Uma sessão nova no topo empurra a lista: a primeira da página seguinte pode repetir.
        const vistas = new Set(atuais.map((s) => s.id));
        return [...atuais, ...novas.filter((s) => !vistas.has(s.id))];
      });
      setTemMais(pagina.length > PAGINA_SESSOES);
    } finally {
      if (meu === pedido.current) setCarregandoMais(false);
    }
  }, [empresaId, lerPagina]);

  const encerrar = useCallback(async (sessaoId: number) => {
    if (!empresaId || !perfilId) throw new Error("Acesso sensível bloqueado. Informe o PIN para continuar.");
    const resultado = await db.portariaEncerrarAtendimento(empresaId, sessaoId, perfilId);
    await carregar({ silencioso: true });
    return resultado;
  }, [carregar, empresaId, perfilId]);

  return { sessoes, loading, error, temMais, carregandoMais, carregarMais, encerrar, recarregar: carregar };
}

export function usePortariaAssuntos() {
  const { empresaId } = useSessaoPortaria();
  const ler = useCallback(() => db.portariaListarAssuntos(empresaId!), [empresaId]);
  const { data, loading, error, carregar } = useLeitura<PortariaAssunto[]>(empresaId ? ler : null, []);

  /** `input.esperadoAtualizadoEm` é o token do assunto que o formulário carregou. */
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

/** Contatos por página; o backend devolve `tem_mais` quando há outra página. */
export const PAGINA_CONTATOS = 100;

export function usePortariaContatos(busca: string) {
  const { empresaId } = useSessaoPortaria();
  const termo = busca.trim();
  const [contatos, setContatos] = useState<PortariaContato[]>([]);
  const [temMais, setTemMais] = useState(false);
  const [loading, setLoading] = useState(Boolean(empresaId));
  const [carregandoMais, setCarregandoMais] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const pedido = useRef(0);
  const carregados = useRef(0);

  const lerPagina = useCallback(
    (offset: number, segundoPlano: boolean) => segundoPlano
      ? db.portariaListarContatos(empresaId!, termo || undefined, PAGINA_CONTATOS, offset, true)
      : db.portariaListarContatos(empresaId!, termo || undefined, PAGINA_CONTATOS, offset),
    [empresaId, termo],
  );

  /**
   * Recarga normal (abertura, busca, Recarregar) volta à primeira página. Recarga silenciosa
   * (depois de uma exclusão ou ao vivo) relê as páginas já abertas, para a lista não encolher.
   */
  const carregar = useCallback(async (opcoes?: OpcoesLeitura) => {
    const meu = ++pedido.current;
    if (!empresaId) {
      setLoading(false);
      return;
    }
    const segundoPlano = Boolean(opcoes?.segundoPlano);
    const manterPaginas = Boolean(opcoes?.silencioso) || segundoPlano;
    const ate = manterPaginas ? Math.max(PAGINA_CONTATOS, carregados.current) : PAGINA_CONTATOS;
    if (!manterPaginas) setLoading(true);
    try {
      const lidos: PortariaContato[] = [];
      let mais = false;
      for (let offset = 0; offset < ate; offset += PAGINA_CONTATOS) {
        const pagina = await lerPagina(offset, segundoPlano);
        if (meu !== pedido.current) return;
        lidos.push(...pagina.itens);
        mais = pagina.tem_mais;
        if (!mais) break;
      }
      carregados.current = lidos.length;
      setContatos(lidos);
      setTemMais(mais);
      setError(null);
    } catch (cause) {
      if (meu !== pedido.current) return;
      // Recarga automática que falhou (sessão bloqueada, rede): a lista fica como estava.
      if (!segundoPlano) setError(mensagem(cause));
    } finally {
      if (meu === pedido.current) {
        setLoading(false);
        setCarregandoMais(false);
      }
    }
  }, [empresaId, lerPagina]);

  useEffect(() => {
    void carregar();
  }, [carregar]);
  useRecargaAoVivo(Boolean(empresaId), carregar);

  /** Próxima página. Uma recarga que começar no meio vence e descarta esta resposta. */
  const carregarMais = useCallback(async () => {
    if (!empresaId) return;
    const meu = ++pedido.current;
    setCarregandoMais(true);
    try {
      const pagina = await lerPagina(carregados.current, false);
      if (meu !== pedido.current) return;
      // O deslocamento conta posições no banco, não linhas na tela.
      carregados.current += pagina.itens.length;
      setContatos((atuais) => {
        // Um contato atualizado sobe para o topo e empurra a lista: o primeiro da página seguinte pode repetir.
        const vistos = new Set(atuais.map((c) => c.id));
        return [...atuais, ...pagina.itens.filter((c) => !vistos.has(c.id))];
      });
      setTemMais(pagina.tem_mais);
    } finally {
      if (meu === pedido.current) setCarregandoMais(false);
    }
  }, [empresaId, lerPagina]);

  const excluir = useCallback(async (contatoId: number) => {
    if (!empresaId) throw new Error("Acesso sensível bloqueado. Informe o PIN para continuar.");
    await db.portariaExcluirContato(empresaId, contatoId);
    await carregar({ silencioso: true });
  }, [carregar, empresaId]);

  return { contatos, loading, error, temMais, carregandoMais, carregarMais, excluir, recarregar: carregar };
}

export function usePortariaConfig() {
  const { empresaId } = useSessaoPortaria();
  const ler = useCallback(() => db.portariaObterConfig(empresaId!), [empresaId]);
  const { data, setData, loading, error, carregar } = useLeitura<PortariaConfig | null>(empresaId ? ler : null, null);

  /** `input.atualizadoEm` é o token da configuração que o formulário carregou. */
  const salvar = useCallback(async (input: Omit<PortariaConfigInput, "empresaId">) => {
    if (!empresaId) throw new Error("Acesso sensível bloqueado. Informe o PIN para continuar.");
    const salva = await db.portariaSalvarConfig({ ...input, empresaId });
    setData(salva);
    return salva;
  }, [empresaId, setData]);

  return { config: data, empresaId, loading, error, salvar, recarregar: carregar };
}
