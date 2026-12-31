import { AlertCircle } from "lucide-react";
import { cn } from "@/lib/utils";

interface FormValidationErrorProps {
  message?: string;
  className?: string;
}

export function FormValidationError({ message, className }: FormValidationErrorProps) {
  if (!message) return null;

  return (
    <p data-erro-campo="" className={cn("text-xs text-destructive flex items-center gap-1 mt-1", className)}>
      <AlertCircle className="h-3 w-3 shrink-0" />
      <span>{message}</span>
    </p>
  );
}
