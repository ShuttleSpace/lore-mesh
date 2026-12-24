declare module 'liblo_ohos.so' {
  export function getCapabilities(): string;
  export function writeFile(path: string, content: string): number;
  export function readFile(path: string): string;
  export function vcs(home: string, commands: string): string;
  const loHost: {
    getCapabilities: () => string;
    writeFile: (path: string, content: string) => number;
    readFile: (path: string) => string;
    vcs: (home: string, commands: string) => string;
  };
  export default loHost;
}
