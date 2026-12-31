import { useState } from "react";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { ErrorAlert } from "@/components/ui/error-alert";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { TabsContent } from "@/components/ui/tabs";
import type { DatabaseSchemaStatus, PostgresBackupToolsStatus } from "@/types";
import type { RestoreMode } from "./detect-restore-mode";
import { CarregandoSkeleton, SkeletonCartoes, SkeletonTexto } from "@/components/ui/skeleton";

export type ConfiguracoesTabInfraProps = {
  canManageProfiles: boolean;
  schemaLoading: boolean;
  schemaStatus: DatabaseSchemaStatus | null;
  schemaError: string | null;
  loadSchemaStatus: () => void | Promise<void>;
  backupLoading: boolean;
  backupToolsStatus: PostgresBackupToolsStatus | null;
  backupError: string | null;
  backupMessage: string | null;
  backupBusy: boolean;
  restoreFilePath: string;
  setRestoreFilePath: (value: string) => void;
  restoreConfirmText: string;
  setRestoreConfirmText: (value: string) => void;
  restoreBusy: boolean;
  restoreError: string | null;
  restoreMessage: string | null;
  restoreMode: RestoreMode;
  restoreReady: boolean;
  loadBackupToolsStatus: () => void | Promise<void>;
  gerarBackupBanco: (adminPin?: string) => void | Promise<void>;
  restaurarBackupBanco: (adminPin: string) => void | Promise<void>;
};

export function ConfiguracoesTabInfra({
  canManageProfiles,
  schemaLoading,
  schemaStatus,
  schemaError,
  loadSchemaStatus,
  backupLoading,
  backupToolsStatus,
  backupError,
  backupMessage,
  backupBusy,
  restoreFilePath,
  setRestoreFilePath,
  restoreConfirmText,
  setRestoreConfirmText,
  restoreBusy,
  restoreError,
  restoreMessage,
  restoreMode,
  restoreReady,
  loadBackupToolsStatus,
  gerarBackupBanco,
  restaurarBackupBanco,
}: ConfiguracoesTabInfraProps) {
  const [adminPin, setAdminPin] = useState("");
  const [confirmarBackup, setConfirmarBackup] = useState(false);
  const [pinBackup, setPinBackup] = useState("");

  function fecharConfirmacaoBackup() {
    setConfirmarBackup(false);
    setPinBackup("");
  }

  return (
    <TabsContent value="infra" className="mt-0 space-y-4 p-5 md:p-6">
      <h2 className="text-xl font-bold">Banco de dados</h2>
      <Card>
        <CardHeader>
          <CardTitle>Atualizações do banco</CardTitle>
        </CardHeader>
        <CardContent className="space-y-4">
          {schemaLoading && !schemaStatus ? (
            <CarregandoSkeleton rotulo="Carregando atualizações do banco"><SkeletonTexto linhas={4} /></CarregandoSkeleton>
          ) : schemaError ? (
            <div className="space-y-2">
              <ErrorAlert variant="warning" message="Não foi possível consultar as atualizações do banco." />
              <details className="text-sm text-muted-foreground">
                <summary className="cursor-pointer">Detalhes técnicos</summary>
                <p className="whitespace-pre-wrap break-words">{schemaError}</p>
              </details>
            </div>
          ) : schemaStatus ? (
            <>
              <div className="grid gap-4 md:grid-cols-4">
                <div className="rounded-lg border bg-muted/40 p-4 text-sm">
                  <div className="text-muted-foreground">Banco</div>
                  <div className="font-medium">{schemaStatus.database_name}</div>
                  <div className="text-xs text-muted-foreground">schema {schemaStatus.schema_name}</div>
                </div>
                <div className="rounded-lg border bg-muted/40 p-4 text-sm">
                  <div className="text-muted-foreground">Versão aplicada</div>
                  <div className="font-medium">{schemaStatus.latest_applied_version ?? "—"}</div>
                </div>
                <div className="rounded-lg border bg-muted/40 p-4 text-sm">
                  <div className="text-muted-foreground">Versão conhecida</div>
                  <div className="font-medium">{schemaStatus.latest_known_version ?? "—"}</div>
                </div>
                <div className="rounded-lg border bg-muted/40 p-4 text-sm">
                  <div className="text-muted-foreground">Migrações</div>
                  <div className="font-medium">{schemaStatus.applied_count} de {schemaStatus.known_count}</div>
                  <div className={`text-xs ${schemaStatus.pending_count === 0 ? "text-status-ok" : "text-status-wait"}`}>
                    {schemaStatus.pending_count === 0 ? "Banco atualizado" : `${schemaStatus.pending_count} pendente(s)`}
                  </div>
                </div>
              </div>

              <p className="text-xs text-muted-foreground">
                A versão aplicada é o maior número aplicado. O total conta os arquivos desta edição.
                As versões 45 e 46 foram reservadas para a edição SaaS.
              </p>

              <details className="space-y-3">
                <summary className="cursor-pointer text-sm font-medium">Detalhes das migrações</summary>
                {schemaStatus.migrations.map((migration) => (
                  <div key={migration.version} className="rounded-lg border p-3 text-sm">
                    <div className="flex items-center justify-between gap-3">
                      <div className="font-medium">v{migration.version} • {migration.description}</div>
                      <span className={migration.applied && migration.success ? "text-status-ok" : "text-status-wait"}>
                        {migration.applied && migration.success ? "aplicada" : "pendente"}
                      </span>
                    </div>
                    <div className="text-xs text-muted-foreground mt-1">
                      {migration.installed_on ? `Instalada em ${new Date(migration.installed_on).toLocaleString("pt-BR")}` : "Ainda não aplicada neste banco"}
                    </div>
                  </div>
                ))}
              </details>
            </>
          ) : null}

          <div className="flex justify-end">
            <Button type="button" variant="outline" onClick={() => void loadSchemaStatus()} disabled={schemaLoading}>
              {schemaLoading ? "Atualizando..." : "Consultar atualizações do banco"}
            </Button>
          </div>

        </CardContent>
      </Card>

      <Card>
        <CardHeader>
          <CardTitle>Cópia de segurança e restauração</CardTitle>
        </CardHeader>
        <CardContent className="space-y-4">
          {!canManageProfiles ? (
            <ErrorAlert
              variant="warning"
              message="O perfil ativo nao possui permissao para validar ferramentas, gerar backups ou executar restore do banco."
            />
          ) : (
            <>
              {backupLoading && !backupToolsStatus ? (
                <CarregandoSkeleton rotulo="Carregando ferramentas de backup"><SkeletonCartoes /></CarregandoSkeleton>
              ) : backupToolsStatus ? (
                <div className="grid gap-4 md:grid-cols-4">
                  <div className="rounded-lg border bg-muted/40 p-4 text-sm">
                    <div className="text-muted-foreground">Banco</div>
                    <div className="font-medium">{backupToolsStatus.database_name}</div>
                  </div>
                  <div className="rounded-lg border bg-muted/40 p-4 text-sm">
                    <div className="text-muted-foreground">Host</div>
                    <div className="font-medium">
                      {backupToolsStatus.host || "localhost"}
                      {backupToolsStatus.port ? `:${backupToolsStatus.port}` : ""}
                    </div>
                  </div>
                  <div className="rounded-lg border bg-muted/40 p-4 text-sm md:col-span-2">
                    <div className="text-muted-foreground">Pasta de backup</div>
                    <div className="font-medium break-all">{backupToolsStatus.backup_directory}</div>
                  </div>
                  <div className="rounded-lg border bg-muted/40 p-4 text-sm md:col-span-4">
                    <div className="text-muted-foreground mb-2">Ferramentas PostgreSQL</div>
                    <div className="grid gap-2 md:grid-cols-3">
                      <div className={backupToolsStatus.pg_dump_available ? "text-status-ok" : "text-status-wait"}>
                        pg_dump: {backupToolsStatus.pg_dump_available ? "disponivel" : "ausente"}
                      </div>
                      <div className={backupToolsStatus.pg_restore_available ? "text-status-ok" : "text-status-wait"}>
                        pg_restore: {backupToolsStatus.pg_restore_available ? "disponivel" : "ausente"}
                      </div>
                      <div className={backupToolsStatus.psql_available ? "text-status-ok" : "text-status-wait"}>
                        psql: {backupToolsStatus.psql_available ? "disponivel" : "ausente"}
                      </div>
                    </div>
                  </div>
                </div>
              ) : null}

              {backupError && (
                <ErrorAlert variant="error" context="Backup" message={backupError} />
              )}

              {backupMessage && (
                <ErrorAlert variant="success" context="Backup" message={backupMessage} />
              )}

              <div className="flex flex-wrap justify-end gap-2">
                <Button type="button" variant="outline" onClick={() => void loadBackupToolsStatus()} disabled={backupLoading || backupBusy || restoreBusy}>
                  {backupLoading ? "Validando..." : "Validar ferramentas"}
                </Button>
                {backupToolsStatus && <Button
                  type="button"
                  onClick={() => {
                    if (backupToolsStatus.exige_pin) {
                      setConfirmarBackup(true);
                    } else {
                      void gerarBackupBanco();
                    }
                  }}
                  disabled={backupBusy || backupLoading || restoreBusy || !backupToolsStatus?.pg_dump_available}
                >
                  {backupBusy ? "Gerando backup..." : "Gerar backup agora"}
                </Button>}
              </div>

              {backupToolsStatus?.exige_pin && (
                <Dialog open={confirmarBackup} onOpenChange={(open) => { if (!open) fecharConfirmacaoBackup(); }}>
                  <DialogContent>
                    <DialogHeader>
                      <DialogTitle>Gerar backup do banco</DialogTitle>
                      <DialogDescription>Confirme seu PIN para gerar o backup completo.</DialogDescription>
                    </DialogHeader>
                    <form className="space-y-4" onSubmit={(event) => {
                      event.preventDefault();
                      if (!pinBackup.trim()) return;
                      fecharConfirmacaoBackup();
                      void gerarBackupBanco(pinBackup);
                    }}>
                      <div className="space-y-2">
                        <Label htmlFor="backup-admin-pin">PIN do administrador</Label>
                        <Input id="backup-admin-pin" type="password" inputMode="numeric" autoComplete="off"
                          maxLength={8} value={pinBackup} onChange={(event) => setPinBackup(event.target.value)} />
                      </div>
                      <DialogFooter>
                        <Button type="button" variant="outline" onClick={fecharConfirmacaoBackup}>Cancelar</Button>
                        <Button type="submit" disabled={!pinBackup.trim() || backupBusy || restoreBusy}>Gerar backup</Button>
                      </DialogFooter>
                    </form>
                  </DialogContent>
                </Dialog>
              )}

              {backupToolsStatus && <div className="space-y-4 border-t pt-4">
                <div>
                  <div className="font-medium">Restauração manual</div>
                  <p className="text-sm text-muted-foreground">
                    Use apenas em manutenção controlada. A restauração substitui os dados atuais do banco configurado.
                  </p>
                </div>

                <ErrorAlert
                  variant="warning"
                  message="Aceita arquivos .dump via pg_restore e .sql via psql. Feche outras rotinas operacionais antes de restaurar."
                />

                <div className="grid gap-4 md:grid-cols-2">
                  <div className="space-y-2 md:col-span-2">
                    <Label htmlFor="restore-file-path">Caminho do arquivo de backup</Label>
                    <Input
                      id="restore-file-path"
                      placeholder="C:/Users/Usuario/Documents/AutoOS/backups/autoos-20260406-153000.dump"
                      value={restoreFilePath}
                      onChange={(event) => setRestoreFilePath(event.target.value)}
                    />
                    <p className="text-xs text-muted-foreground">
                      Informe o caminho absoluto completo. O app aceita somente .dump e .sql.
                    </p>
                  </div>

                  <div className="space-y-2">
                    <Label htmlFor="restore-confirm-text">Confirmação</Label>
                    <Input
                      id="restore-confirm-text"
                      placeholder="Digite RESTAURAR"
                      value={restoreConfirmText}
                      onChange={(event) => setRestoreConfirmText(event.target.value.toUpperCase())}
                    />
                  </div>

                  <div className="space-y-2">
                    <Label htmlFor="restore-admin-pin">PIN do administrador</Label>
                    <Input
                      id="restore-admin-pin"
                      type="password"
                      inputMode="numeric"
                      autoComplete="off"
                      maxLength={8}
                      value={adminPin}
                      onChange={(event) => setAdminPin(event.target.value)}
                    />
                  </div>

                  <div className="space-y-2">
                    <Label>Ferramenta detectada</Label>
                    <div className="rounded-md border bg-muted/40 px-3 py-2 text-sm">
                      {restoreMode === "pg_restore"
                        ? "pg_restore (.dump)"
                        : restoreMode === "psql"
                          ? "psql (.sql)"
                          : "aguardando arquivo .dump ou .sql"}
                    </div>
                  </div>
                </div>

                <div className="flex justify-end">
                  <Button
                    type="button"
                    variant="destructive"
                    onClick={() => {
                      setAdminPin("");
                      void restaurarBackupBanco(adminPin);
                    }}
                    disabled={
                      restoreBusy
                      || backupBusy
                      || backupLoading
                      || !restoreMode
                      || !restoreReady
                      || !restoreFilePath.trim()
                      || !adminPin.trim()
                      || restoreConfirmText.trim().toUpperCase() !== "RESTAURAR"
                    }
                  >
                    {restoreBusy ? "Restaurando backup..." : "Restaurar backup agora"}
                  </Button>
                </div>
              </div>}

              {restoreError && (
                <ErrorAlert variant="error" context="Restore" message={restoreError} />
              )}

              {restoreMessage && (
                <ErrorAlert variant="success" context="Restore" message={restoreMessage} />
              )}
            </>
          )}
        </CardContent>
      </Card>

    </TabsContent>
  );
}
