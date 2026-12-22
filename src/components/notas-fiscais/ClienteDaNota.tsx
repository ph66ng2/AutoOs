import { useState } from "react";
import { Loader2, Search, X } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { nomeExibicaoCliente, documentoExibicaoCliente } from "@/components/clientes/cliente-display-utils";
import { useBuscaClienteNota } from "@/hooks/useNotasFiscais";

export interface ClienteEscolhido {
  id: number;
  nome: string;
}

/** Vínculo opcional com um cliente: busca curta, sem cadastro (cliente novo é em Clientes). */
export function ClienteDaNota({ valor, onChange }: { valor: ClienteEscolhido | null; onChange: (cliente: ClienteEscolhido | null) => void }) {
  const [termo, setTermo] = useState("");
  const { resultados, buscando } = useBuscaClienteNota(valor ? "" : termo);

  return (
    <div className="relative space-y-2">
      <Label htmlFor="nf-cliente">Cliente</Label>
      {valor ? (
        <div className="flex h-10 items-center gap-2 rounded-lg border px-3 text-sm">
          <span className="min-w-0 flex-1 truncate font-semibold">{valor.nome}</span>
          <Button type="button" variant="ghost" size="icon" className="h-7 w-7" aria-label="Tirar cliente" onClick={() => { onChange(null); setTermo(""); }}>
            <X className="h-4 w-4" />
          </Button>
        </div>
      ) : (
        <>
          <div className="relative">
            <Search className="absolute left-3 top-1/2 h-4 w-4 -translate-y-1/2 text-muted-foreground" aria-hidden="true" />
            <Input
              id="nf-cliente"
              role="combobox"
              aria-expanded={resultados.length > 0}
              aria-controls="nf-cliente-opcoes"
              autoComplete="off"
              placeholder="Nome, CPF ou CNPJ"
              value={termo}
              onChange={(evento) => setTermo(evento.target.value)}
              className="pl-9"
            />
            {buscando && <Loader2 className="absolute right-3 top-1/2 h-4 w-4 -translate-y-1/2 animate-spin text-muted-foreground" aria-label="Buscando" />}
          </div>
          {resultados.length > 0 && (
            <ul id="nf-cliente-opcoes" role="listbox" className="absolute inset-x-0 top-full z-10 mt-1 overflow-hidden rounded-lg border bg-popover shadow-md">
              {resultados.map((cliente) => (
                <li key={cliente.id} role="option" aria-selected={false}>
                  <button
                    type="button"
                    className="block w-full px-3 py-2 text-left text-sm hover:bg-muted focus-visible:bg-muted focus-visible:outline-none"
                    onClick={() => {
                      onChange({ id: cliente.id!, nome: nomeExibicaoCliente(cliente) });
                      setTermo("");
                    }}
                  >
                    <span className="block truncate font-semibold">{nomeExibicaoCliente(cliente)}</span>
                    <span className="block truncate text-xs text-muted-foreground">{documentoExibicaoCliente(cliente)}</span>
                  </button>
                </li>
              ))}
            </ul>
          )}
        </>
      )}
    </div>
  );
}
