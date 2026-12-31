import { useCallback, useEffect, useState } from "react";
import { normalizarDocumento, tipoDocumento } from "@/lib/documento";
import { db } from "@/lib/db";
import type { Cliente, ClienteContato } from "@/types";

export type AcessoPortalCliente = {
  /** Login do portal (CPF ou CNPJ sem máscara; o CNPJ pode ter letras). Null quando o cadastro não tem documento válido. */
  documento: string | null;
  /** Contatos ativos com acesso ao portal (responder ou só acompanhar). */
  contatos: ClienteContato[];
};

function loginDoPortal(valor?: string | null): string | null {
  return tipoDocumento(valor) ? normalizarDocumento(valor) : null;
}

/** Login do portal e quem do cliente tem acesso a ele. `versao` muda para recarregar após alterar contatos. */
export function useAcessoPortalCliente(clienteId?: number | null, empresaId?: number | null, versao = 0) {
  const [data, setData] = useState<AcessoPortalCliente | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const carregar = useCallback(async () => {
    if (!clienteId) {
      setData(null);
      return;
    }
    setLoading(true);
    setError(null);
    try {
      const cliente: Cliente | null = await db.buscarCliente(clienteId);
      const empresa = empresaId ?? cliente?.empresa_id;
      const todos = empresa ? await db.listarClienteContatos(clienteId, empresa) : [];
      const contatos = todos.filter(
        (contato) => contato.ativo && (contato.portal_acesso === "DECIDIR" || contato.portal_acesso === "ACOMPANHAR"),
      );
      setData({ documento: loginDoPortal(cliente?.documento || cliente?.cpf_cnpj), contatos });
    } catch (cause) {
      setData(null);
      setError(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setLoading(false);
    }
  }, [clienteId, empresaId]);

  useEffect(() => {
    void carregar();
  }, [carregar, versao]);

  /** Senha atual do contato para a equipe repassar; null quando não foi guardada (criada antes da 0064 ou trocada). */
  const verSenha = useCallback((contatoId: number) => db.verSenhaPortalContato(contatoId), []);

  return { data, loading, error, verSenha, recarregar: carregar };
}
