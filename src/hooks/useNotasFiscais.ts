import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { argSegundoPlano } from "@/lib/ao-vivo";
import { useAtualizacaoAoVivo, useDestaquesAoVivo } from "@/hooks/useAtualizacaoAoVivo";
import { db } from "@/lib/db";
import { useSensitiveAccess } from "@/hooks/useSensitiveAccess";
import type { ArquivoDaNotaInput, Cliente, EdicaoNotaFiscalInput, NotaFiscal, NovaNotaFiscalInput, ResultadoArquivoNota } from "@/types";

export interface UseNotasFiscaisParams {
  busca?: string;
  /** AAAA-MM-DD, inclusivo. */
  de?: string;
  ate?: string;
  /** Aba da OS: só as notas desta OS. */
  equipamentoId?: number;
  /** Página apresentada pela interface, iniciando em 1. */
  pagina?: number;
  /** Sem permissão (ou sessão bloqueada) não consulta nada. */
  habilitado?: boolean;
}

type Resultado<T = void> = { sucesso: true; valor: T } | { sucesso: false; erro: string };

function mensagem(err: unknown, padrao: string): string {
  if (typeof err === "string" && err.trim()) return err;
  if (err instanceof Error && err.message) return err.message;
  return padrao;
}

/**
 * Notas fiscais da empresa (ou de uma OS), no padrão dos hooks de domínio: `carregar` explícito,
 * mutações que recarregam e recarga silenciosa quando outro computador muda `notas_fiscais`.
 */
export function useNotasFiscais(params: UseNotasFiscaisParams = {}) {
  const { status } = useSensitiveAccess();
  const sessao = status?.unlocked
    ? `${status.active_profile_id ?? ""}:${status.active_empresa_id ?? ""}`
    : "bloqueada";
  const habilitado = params.habilitado !== false && status?.unlocked === true;
  const [notas, setNotas] = useState<NotaFiscal[]>([]);
  const [total, setTotal] = useState(0);
  const [loading, setLoading] = useState(params.habilitado !== false);
  const [error, setError] = useState<string | null>(null);

  const requestIdRef = useRef(0);
  const carregouUmaVez = useRef(false);
  const cargaVisivelPendente = useRef(false);
  const recargaPendente = useRef(false);
  const mountedRef = useRef(false);
  const paramsRef = useRef(params);
  const sessaoRef = useRef(sessao);

  useLayoutEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      requestIdRef.current += 1;
    };
  }, []);

  useLayoutEffect(() => {
    paramsRef.current = params;
    if (sessaoRef.current !== sessao) {
      sessaoRef.current = sessao;
      requestIdRef.current += 1;
      cargaVisivelPendente.current = false;
      recargaPendente.current = false;
      carregouUmaVez.current = false;
      setNotas([]);
      setTotal(0);
      setError(null);
      setLoading(habilitado);
    }
    requestIdRef.current += 1;
  }, [params.busca, params.de, params.ate, params.equipamentoId, params.pagina, params.habilitado, sessao, habilitado]);

  const carregar = useCallback(async (opcoes?: { silencioso?: boolean }) => {
    if (!mountedRef.current) return;
    const atuais = paramsRef.current;
    if (atuais.habilitado === false || !status?.unlocked || sessaoRef.current !== sessao) {
      setNotas([]);
      setTotal(0);
      setLoading(false);
      return;
    }
    const silencioso = opcoes?.silencioso === true;
    if (silencioso && cargaVisivelPendente.current) {
      recargaPendente.current = true;
      return;
    }
    const requestId = ++requestIdRef.current;
    const atual = () => mountedRef.current && requestIdRef.current === requestId;
    if (!silencioso) {
      cargaVisivelPendente.current = true;
      setLoading(true);
      setError(null);
    }
    try {
      const pagina = await db.listarNotasFiscais(
        {
          busca: atuais.busca?.trim() || undefined,
          de: atuais.de || undefined,
          ate: atuais.ate || undefined,
          equipamento_id: atuais.equipamentoId,
          pagina: Math.max(atuais.pagina ?? 1, 1),
        },
        ...argSegundoPlano(silencioso),
      );
      if (!atual()) return;
      carregouUmaVez.current = true;
      setError(null);
      setNotas(pagina.itens);
      setTotal(pagina.total);
    } catch (err) {
      if (!atual() || (silencioso && carregouUmaVez.current)) return;
      setError(mensagem(err, "Erro ao carregar as notas fiscais"));
    } finally {
      if (atual()) {
        cargaVisivelPendente.current = false;
        setLoading(false);
        if (!silencioso && recargaPendente.current) {
          recargaPendente.current = false;
          void carregar({ silencioso: true });
        }
      }
    }
  // A chave da sessão identifica o escopo dos dados de empresa e perfil.
  // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [sessao, status?.unlocked]);

  useEffect(() => {
    void carregar();
    return () => {
      requestIdRef.current += 1;
      cargaVisivelPendente.current = false;
      recargaPendente.current = false;
    };
  }, [carregar, params.busca, params.de, params.ate, params.equipamentoId, params.pagina, params.habilitado, sessao]);

  const { destaques, lembrar } = useDestaquesAoVivo(notas, (nota) => nota.id, (nota) => nota.atualizado_em);

  useAtualizacaoAoVivo(["notas_fiscais"], () => {
    if (paramsRef.current.habilitado === false) return;
    if (cargaVisivelPendente.current) {
      recargaPendente.current = true;
      return;
    }
    lembrar();
    void carregar({ silencioso: true });
  });

  const anexar = async (input: NovaNotaFiscalInput): Promise<Resultado<number>> => {
    try {
      const id = await db.anexarNotaFiscal(input);
      await carregar();
      return { sucesso: true, valor: id };
    } catch (err) {
      return { sucesso: false, erro: mensagem(err, "Não foi possível anexar a nota.") };
    }
  };

  const editar = async (input: EdicaoNotaFiscalInput): Promise<Resultado> => {
    try {
      await db.editarNotaFiscal(input);
      await carregar();
      return { sucesso: true, valor: undefined };
    } catch (err) {
      return { sucesso: false, erro: mensagem(err, "Não foi possível salvar a nota.") };
    }
  };

  const acrescentarArquivo = async (input: ArquivoDaNotaInput): Promise<Resultado<ResultadoArquivoNota>> => {
    try {
      const valor = await db.acrescentarArquivoNotaFiscal(input);
      await carregar();
      return { sucesso: true, valor };
    } catch (err) {
      return { sucesso: false, erro: mensagem(err, "Não foi possível enviar o arquivo.") };
    }
  };

  const excluir = async (id: number): Promise<Resultado> => {
    try {
      await db.excluirNotaFiscal(id);
      await carregar();
      return { sucesso: true, valor: undefined };
    } catch (err) {
      return { sucesso: false, erro: mensagem(err, "Não foi possível apagar a nota.") };
    }
  };

  return { notas, total, loading, error, destaques, anexar, editar, acrescentarArquivo, excluir, recarregar: carregar };
}

/** Leitura do XML para conferência antes de salvar (falha vira aviso na tela). */
export function useLeituraXmlNota() {
  return useCallback((conteudoBase64: string) => db.lerXmlNotaFiscal(conteudoBase64), []);
}

/** Leitura do PDF (DANFE/DANFSe) quando a nota não tem XML; falha vira aviso na tela. */
export function useLeituraPdfNota() {
  return useCallback((conteudoBase64: string) => db.lerPdfNotaFiscal(conteudoBase64), []);
}

/** Abrir (prévia do PDF) e baixar (Documentos/AutoOS/NotasFiscais) um arquivo da nota. */
export function useArquivosNota() {
  const abrir = useCallback((arquivoId: number) => db.abrirArquivoNotaFiscal(arquivoId), []);
  const baixar = useCallback((arquivoId: number) => db.baixarArquivoNotaFiscal(arquivoId), []);
  return { abrir, baixar };
}

/** Busca de cliente para vincular à nota: até 6 resultados, com espera de 250 ms. */
export function useBuscaClienteNota(termo: string) {
  const [resultados, setResultados] = useState<Cliente[]>([]);
  const [buscando, setBuscando] = useState(false);
  useEffect(() => {
    const busca = termo.trim();
    if (busca.length < 2) {
      setResultados([]);
      setBuscando(false);
      return;
    }
    let ativo = true;
    setBuscando(true);
    const timer = window.setTimeout(() => {
      db.listarClientes(busca)
        .then((clientes) => { if (ativo) setResultados(clientes.slice(0, 6)); })
        .catch(() => { if (ativo) setResultados([]); })
        .finally(() => { if (ativo) setBuscando(false); });
    }, 250);
    return () => {
      ativo = false;
      window.clearTimeout(timer);
    };
  }, [termo]);
  return { resultados, buscando };
}
