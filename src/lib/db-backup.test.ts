import { expect, it, vi } from "vitest";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));

import { db } from "./db";

it("envia as duas confirmações da restauração ao comando IPC", async () => {
  await db.restaurarBackupPostgres("/backups/exemplo.dump", "RESTAURAR", "");
  expect(invoke).toHaveBeenCalledWith("restaurar_backup_postgres", {
    filePath: "/backups/exemplo.dump",
    confirmacao: "RESTAURAR",
    adminPin: "",
  });
});
