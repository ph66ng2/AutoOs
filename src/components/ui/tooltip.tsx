import * as React from "react"
import * as TooltipPrimitive from "@radix-ui/react-tooltip"

import { cn } from "@/lib/utils"
import { useModalAbriuPorCima } from "@/lib/camadas-modais"

const TooltipProvider = TooltipPrimitive.Provider

const Tooltip = TooltipPrimitive.Root

const TooltipTrigger = TooltipPrimitive.Trigger

const TooltipContent = React.forwardRef<
  React.ElementRef<typeof TooltipPrimitive.Content>,
  React.ComponentPropsWithoutRef<typeof TooltipPrimitive.Content>
>(({ className, sideOffset = 4, ...props }, ref) => {
  // Dica da tela de trás não vaza por cima de um modal que abriu depois dela.
  const modalPorCima = useModalAbriuPorCima()
  return (
  <TooltipPrimitive.Content
    ref={ref}
    sideOffset={sideOffset}
    hidden={modalPorCima || undefined}
    className={cn(
      "z-50 overflow-hidden rounded-md border bg-popover px-3 py-2 text-sm text-popover-foreground shadow-md animate-in fade-in-0 zoom-in-95 data-[state=closed]:animate-out data-[state=closed]:fade-out-0 data-[state=closed]:zoom-out-95 data-[side=bottom]:slide-in-from-top-2 data-[side=left]:slide-in-from-right-2 data-[side=right]:slide-in-from-left-2 data-[side=top]:slide-in-from-bottom-2",
      className
    )}
    {...props}
  />
  )
})
TooltipContent.displayName = TooltipPrimitive.Content.displayName

/**
 * Dica do app no lugar do `title` nativo: some quando um modal abre por cima e funciona em botão
 * desabilitado (o gatilho é um span em volta). A dica é só complemento; o botão tem o próprio nome.
 */
function ComDica({ dica, children }: { dica?: React.ReactNode; children: React.ReactNode }) {
  if (!dica) return <>{children}</>
  return (
    <TooltipProvider delayDuration={300}>
      <Tooltip>
        <TooltipTrigger asChild>
          <span className="inline-flex">{children}</span>
        </TooltipTrigger>
        <TooltipContent className="max-w-xs text-[13px]">{dica}</TooltipContent>
      </Tooltip>
    </TooltipProvider>
  )
}

export { Tooltip, TooltipTrigger, TooltipContent, TooltipProvider, ComDica }
