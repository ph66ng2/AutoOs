import { fireEvent, render, screen, within } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { Tabs } from "@/components/ui/tabs";
import { ConfiguracoesTabInfra, type ConfiguracoesTabInfraProps } from "./ConfiguracoesTabInfra";

function abrirBanco(overrides: Partial<ConfiguracoesTabInfraProps> = {}) {
  const gerarBackupBanco = vi.fn();
  render(
    <Tabs value="infra">
      <ConfiguracoesTabInfra
        canManageProfiles
        schemaLoading={false}
        schemaStatus={null}
        schemaError={null}
        loadSchemaStatus={vi.fn()}
        backupLoading={false}
        backupToolsStatus={{
          database_name: "autoos",
          backup_directory: "/backups",
          exige_pin: true,
          pg_dump_available: true,
          pg_restore_available: true,
          psql_available: true,
        }}
        backupError={null}
        backupMessage={null}
        backupBusy={false}
        restoreFilePath=""
        setRestoreFilePath={vi.fn()}
        restoreConfirmText=""
        setRestoreConfirmText={vi.fn()}
        restoreBusy={false}
        restoreError={null}
        restoreMessage={null}
        restoreMode={null}
        restoreReady={false}
        loadBackupToolsStatus={vi.fn()}
        gerarBackupBanco={gerarBackupBanco}
        restaurarBackupBanco={vi.fn()}
        {...overrides}
      />
    </Tabs>,
  );
  return gerarBackupBanco;
}

it("abre a confirmação de PIN para backup compartilhado e impede envio vazio", () => {
  const gerarBackupBanco = abrirBanco();
  fireEvent.click(screen.getByRole("button", { name: "Gerar backup agora" }));
  const dialogo = within(screen.getByRole("dialog"));
  expect(dialogo.getByLabelText("PIN do administrador")).toHaveAttribute("type", "password");
  expect(dialogo.getByRole("button", { name: "Gerar backup" })).toBeDisabled();
  expect(gerarBackupBanco).not.toHaveBeenCalled();
});

it("oculta as ações de backup e restore quando a plataforma nega acesso", () => {
  abrirBanco({
    backupToolsStatus: null,
    backupError: "Backup e restauração completos do banco compartilhado exigem o administrador da plataforma.",
  });
  expect(screen.getByText(/exigem o administrador da plataforma/)).toBeVisible();
  expect(screen.queryByRole("button", { name: "Gerar backup agora" })).not.toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Restaurar backup agora" })).not.toBeInTheDocument();
});

it("gera backup local sem abrir a confirmação de PIN", () => {
  const gerarBackupBanco = abrirBanco({
    backupToolsStatus: {
      database_name: "autoos",
      backup_directory: "/backups",
      exige_pin: false,
      pg_dump_available: true,
      pg_restore_available: true,
      psql_available: true,
    },
  });
  fireEvent.click(screen.getByRole("button", { name: "Gerar backup agora" }));
  expect(gerarBackupBanco).toHaveBeenCalledWith();
  expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
});
