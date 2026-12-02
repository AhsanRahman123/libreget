export interface ConfirmRequest {
  message: string;
  confirmLabel?: string;
  cancelLabel?: string;
  destructive?: boolean;
}

type PendingConfirm = ConfirmRequest & {
  resolve: (accepted: boolean) => void;
};

let pending = $state<PendingConfirm | null>(null);

export function getPendingConfirm(): PendingConfirm | null {
  return pending;
}

export function askConfirm(
  message: string,
  options: Omit<ConfirmRequest, "message"> = {},
): Promise<boolean> {
  if (pending) {
    pending.resolve(false);
    pending = null;
  }
  return new Promise((resolve) => {
    pending = {
      message,
      confirmLabel: options.confirmLabel,
      cancelLabel: options.cancelLabel,
      destructive: options.destructive ?? true,
      resolve,
    };
  });
}

export function resolvePendingConfirm(accepted: boolean): void {
  const current = pending;
  pending = null;
  current?.resolve(accepted);
}
