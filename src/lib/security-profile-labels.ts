import { SENSITIVE_PERMISSION_LABELS, type SensitivePermission } from "@/types";

export function securityRoleLabel(role?: string | null): string {
  if (!role) return "Perfil não identificado";
  if (role === "ADMIN") return "Administrador";
  if (role === "CUSTOM") return "Personalizado";
  if (role === "ATENDENTE") return "Recepção";
  if (role === "FINANCEIRO") return "Financeiro";
  if (role === "TECNICO") return "Técnico";
  return role.toLowerCase().replace(/_/g, " ").replace(/\b\w/g, (letter) => letter.toUpperCase());
}

export function securityPermissionLabel(permission: string): string {
  if (!Object.prototype.hasOwnProperty.call(SENSITIVE_PERMISSION_LABELS, permission)) {
    return "Permissão adicional";
  }
  const label = SENSITIVE_PERMISSION_LABELS[permission as SensitivePermission];
  return label.charAt(0).toLocaleUpperCase("pt-BR") + label.slice(1);
}
