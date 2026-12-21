export type TokenProvider = () => string | undefined | Promise<string | undefined>;

export class AuthContext {
  private provider?: TokenProvider;

  constructor(token?: string | TokenProvider) {
    if (typeof token === 'string') this.provider = () => token;
    else this.provider = token;
  }

  set(token: string | TokenProvider | undefined): void {
    if (typeof token === 'string') this.provider = () => token;
    else this.provider = token;
  }

  clear(): void { this.provider = undefined; }

  async token(): Promise<string | undefined> {
    if (!this.provider) return undefined;
    const value = await this.provider();
    return value && value.trim() ? value.trim() : undefined;
  }
}
