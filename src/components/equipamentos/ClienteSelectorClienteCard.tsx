import { rotuloStatusEquipamento } from "@/pages/equipamentos/equipamento-anterior";
import {
  Building2,
  Mail,
  MapPin,
  Phone,
  Printer,
  User,
  Check,
  X,
} from "lucide-react";
import { Button } from "@/components/ui/button";
import { Badge } from "@/components/ui/badge";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { nomeExibicaoCliente, telefoneExibicaoCliente } from "@/components/clientes/cliente-display-utils";
import type { Cliente, Equipamento } from "@/types";
import { formatarDocumento } from "@/lib/validations";
import { useLocation, useNavigate } from "react-router-dom";
import { CarregandoSkeleton, SkeletonLista } from "@/components/ui/skeleton";

export function ClienteSelectorClienteCard({
  cliente,
  equipamentosCliente,
  carregandoEquip,
  readOnly,
  onRemover,
  onEquipamentoSelecionado,
}: {
  cliente: Cliente;
  equipamentosCliente: Equipamento[];
  carregandoEquip: boolean;
  readOnly: boolean;
  onRemover: () => void;
  onEquipamentoSelecionado?: (equipamento: Equipamento) => void;
}) {
  const navigate = useNavigate();
  const location = useLocation();
  const c = cliente;
  return (
    <Card className="border-status-ok/30 bg-status-ok-bg/30">
      <CardHeader className="py-3 px-4">
        <div className="flex items-center justify-between">
          <CardTitle className="text-sm flex items-center gap-2">
            <Check className="h-4 w-4 text-status-ok" />
            Cliente Vinculado
            {c.tipo_pessoa === "PJ" ? (
              <Badge variant="outline" className="bg-status-work-bg text-status-work border-status-work/30 text-xs">
                <Building2 className="h-3 w-3 mr-1" />PJ
              </Badge>
            ) : (
              <Badge variant="outline" className="bg-status-work-bg text-status-work border-status-work/30 text-xs">
                <User className="h-3 w-3 mr-1" />PF
              </Badge>
            )}
          </CardTitle>
          {!readOnly && (
            <Button variant="ghost" size="icon" className="h-7 w-7" onClick={onRemover} title="Remover vínculo">
              <X className="h-4 w-4 text-muted-foreground" />
            </Button>
          )}
        </div>
      </CardHeader>
      <CardContent className="px-4 pb-4 space-y-3">
        <div className="grid grid-cols-2 gap-2 text-sm">
          <div>
            <span className="text-muted-foreground">Nome:</span>
            <p className="font-medium">{nomeExibicaoCliente(c)}</p>
            {c.tipo_pessoa === "PJ" && c.razao_social && (
              <p className="text-xs text-muted-foreground">{c.razao_social}</p>
            )}
          </div>
          <div>
            <span className="text-muted-foreground">Documento:</span>
            <p className="font-medium font-mono text-xs">
              {formatarDocumento(c.documento || c.cpf_cnpj || "")}
            </p>
          </div>
        </div>
        <div className="grid grid-cols-2 gap-2 text-sm">
          <div className="flex items-center gap-1">
            <Phone className="h-3 w-3 text-muted-foreground" />
            <span>{telefoneExibicaoCliente(c.telefone)}</span>
          </div>
          {c.email && (
            <div className="flex items-center gap-1">
              <Mail className="h-3 w-3 text-muted-foreground" />
              <span className="truncate">{c.email}</span>
            </div>
          )}
        </div>
        {(c.cidade || c.uf) && (
          <div className="flex items-center gap-1 text-sm text-muted-foreground">
            <MapPin className="h-3 w-3" />
            <span>{c.cidade && c.uf ? `${c.cidade}/${c.uf}` : c.cidade || c.uf}</span>
          </div>
        )}

        {carregandoEquip ? (
          <CarregandoSkeleton rotulo="Carregando equipamentos..." className="border-t pt-2 mt-2"><SkeletonLista itens={2} compacta /></CarregandoSkeleton>
        ) : equipamentosCliente.length > 0 ? (
          <div className="border-t pt-2 mt-2">
            <p className="text-xs font-semibold text-muted-foreground mb-1 flex items-center gap-1">
              <Printer className="h-3 w-3" />
              {equipamentosCliente.length} equipamento(s) anterior(es)
            </p>
            <div className="space-y-1 max-h-32 overflow-y-auto overscroll-contain pb-1">
              {equipamentosCliente.map((eq) => (
                <button key={eq.id} type="button" onClick={() => onEquipamentoSelecionado ? onEquipamentoSelecionado(eq) : navigate(location.pathname.startsWith("/balcao") ? "/balcao" : "/equipamentos", { state: location.pathname.startsWith("/balcao") ? { counterEquipmentId: eq.id } : { equipamentoId: eq.id } })} className="flex w-full items-center justify-between rounded border bg-card/50 p-2 text-left text-xs hover:border-primary hover:bg-acc-soft">
                  <span className="font-medium">{eq.marca} {eq.modelo} <span className="font-mono text-muted-foreground">• SN …{eq.serial_number.slice(-4)}</span></span>
                  <span className={`px-2 py-0.5 rounded-full text-xs font-medium ${
                    (eq.status === "ENTREGUE" || eq.status === "PRONTO") ? "bg-status-ok-bg text-status-ok" :
                    eq.status === "EM_MANUTENCAO" ? "bg-status-work-bg text-status-work" :
                    "bg-muted text-foreground"
                  }`}>
                    {rotuloStatusEquipamento(eq.status).toLocaleLowerCase("pt-BR").replace(/^./, (letra) => letra.toLocaleUpperCase("pt-BR"))}
                  </span>
                </button>
              ))}
            </div>
          </div>
        ) : null}
      </CardContent>
    </Card>
  );
}
