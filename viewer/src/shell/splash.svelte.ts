/** What covers the page until a project's map can be drawn, or says why it cannot. */
export class SplashModel {
  text = $state<string | null>(null);
  hint = $state<string | null>(null);
  failed = $state(false);
  /** Offers the way back to the project list. */
  home = $state(false);

  progress(text: string): void {
    this.text = text;
    this.hint = null;
    this.failed = false;
    this.home = false;
  }

  fail(text: string, { home = false, hint = null as string | null } = {}): void {
    this.text = text;
    this.hint = hint;
    this.failed = true;
    this.home = home;
  }

  hide(): void {
    this.text = null;
  }
}
