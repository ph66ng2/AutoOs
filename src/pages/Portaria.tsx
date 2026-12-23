/**
 * Portaria Digital (/portaria): atendimentos do bot de triagem no WhatsApp do suporte, assuntos e
 * responsáveis, concorrentes, contatos (LGPD) e configuração. Ver docs/PORTARIA_DIGITAL.md.
 */
import { useCallback } from "react";
import { Lock } from "lucide-react";
import { PageHeader } from "@/components/PageHeader";
import { Card, CardContent } from "@/components/ui/card";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { PortariaSessoes } from "@/components/portaria/PortariaSessoes";
import { PortariaAssuntos } from "@/components/portaria/PortariaAssuntos";
import { PortariaConcorrentes } from "@/components/portaria/PortariaConcorrentes";
import { PortariaContatos } from "@/components/portaria/PortariaContatos";
import { PortariaConfiguracao } from "@/components/portaria/PortariaConfiguracao";
import { useSensitiveAccess } from "@/hooks/useSensitiveAccess";
import { useEstadoLembrado } from "@/hooks/useEstadoLembrado";
import { EscopoAvisoAoSair, useAvisoAoSair } from "@/hooks/useAvisoAoSair";
import { useEscSai } from "@/hooks/useEscSai";
import { SENSITIVE_PERMISSIONS } from "@/types";

const ABAS = [
  ["atendimentos", "Atendimentos"],
  ["assuntos", "Assuntos e responsáveis"],
  ["concorrentes", "Concorrentes"],
  ["contatos", "Contatos (LGPD)"],
  ["configuracao", "Configuração e feriados"],
] as const;
type Aba = (typeof ABAS)[number][0];

export default function Portaria() {
  const [aba, setAba] = useEstadoLembrado<Aba>("portaria:aba", "atendimentos");
  const { hasPermission, ensureSensitiveAccess } = useSensitiveAccess();
  // Configurar a portaria é configurar comunicação externa; excluir um contato é excluir registro.
  const podeConfigurar = hasPermission(SENSITIVE_PERMISSIONS.COMMUNICATION_SETTINGS);
  const podeExcluir = hasPermission(SENSITIVE_PERMISSIONS.DELETE_RECORDS);

  const liberarExclusao = useCallback(() => ensureSensitiveAccess({
    title: "Excluir contato da portaria",
    description: "Informe o PIN para excluir os dados do contato.",
    permission: SENSITIVE_PERMISSIONS.DELETE_RECORDS,
  }), [ensureSensitiveAccess]);

  // Um aviso só para a página: a configuração informa se está pela metade pelo escopo. Menu,
  // Ctrl+K e voltar perguntam pelo bloqueio; trocar de aba (que desmonta o formulário) e Esc
  // passam por `sairComAviso`.
  const avisoAoSair = useAvisoAoSair(false);
  const { sairComAviso } = avisoAoSair;
  const trocarDeAba = useCallback((proxima: Aba) => {
    sairComAviso(() => setAba(proxima));
  }, [sairComAviso, setAba]);
  useEscSai(avisoAoSair.algoNaoSalvo, () => trocarDeAba("atendimentos"));

  const somenteLeitura = !podeConfigurar && aba !== "atendimentos" && aba !== "contatos";

  return (
    <EscopoAvisoAoSair aviso={avisoAoSair}>
    <div className="space-y-secao">
      <PageHeader titulo="Triagem WhatsApp" />
      {avisoAoSair.dialogo}
      <Card className="rounded-2xl">
        <CardContent className="space-y-4 p-borda">
          <Tabs value={aba} onValueChange={(valor) => trocarDeAba(valor as Aba)}>
            <TabsList className="h-auto flex-wrap justify-start">
              {ABAS.map(([valor, rotulo]) => (
                <TabsTrigger key={valor} value={valor}>{rotulo}</TabsTrigger>
              ))}
            </TabsList>
            {somenteLeitura && (
              <p className="mt-4 flex items-center gap-2 rounded-xl bg-muted px-4 py-3 text-sm">
                <Lock className="h-4 w-4 shrink-0" aria-hidden="true" />
                <span>Para alterar, troque para um perfil com <strong>Configurar comunicação externa</strong>.</span>
              </p>
            )}
            <TabsContent value="atendimentos" className="mt-4"><PortariaSessoes /></TabsContent>
            <TabsContent value="assuntos" className="mt-4"><PortariaAssuntos podeEditar={podeConfigurar} /></TabsContent>
            <TabsContent value="concorrentes" className="mt-4"><PortariaConcorrentes podeEditar={podeConfigurar} /></TabsContent>
            <TabsContent value="contatos" className="mt-4"><PortariaContatos podeExcluir={podeExcluir} pedirLiberacao={liberarExclusao} /></TabsContent>
            <TabsContent value="configuracao" className="mt-4"><PortariaConfiguracao podeEditar={podeConfigurar} /></TabsContent>
          </Tabs>
        </CardContent>
      </Card>
    </div>
    </EscopoAvisoAoSair>
  );
}
