import {
  loadTelegramView,
  saveTelegramView,
  type TelegramViewState,
} from "$lib/telegram-pager";

/**
 * Round 8: Telegram view state lives OUTSIDE the page component.
 * Leaving the Telegram section destroys the page; this module (plus a
 * localStorage copy) remembers channel, tab, page, sort+direction and
 * scroll position so returning lands exactly where Pranto left it
 * instead of resetting to the chat list.
 */

let view = $state<TelegramViewState>(loadTelegramView());

export function getTelegramView(): TelegramViewState {
  return view;
}

export function updateTelegramView(patch: Partial<TelegramViewState>): void {
  view = { ...view, ...patch };
  saveTelegramView(view);
}

export function resetTelegramViewChat(): void {
  updateTelegramView({ chat: null, page: 1, scrollTop: 0, mediaSearch: "" });
}
