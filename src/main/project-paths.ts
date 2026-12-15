/** Explicit rename only. Session buckets can collide: move only paths whose
 * SDK header was discovered under the exact original cwd. */
export class ProjectPaths {
  constructor(
    readonly directories: ReadonlyMap<string, string>,
    readonly sessions: ReadonlyMap<string, string>,
    readonly owners: ReadonlyMap<string, string>
  ) {}

  cwd = (path: string) => this.directories.get(path) ?? path
  session = (path: string) => this.sessions.get(path) ?? path

  record<T extends { cwd: string; sessionPath: string | null }>(row: T): T {
    return { ...row, cwd: this.cwd(row.cwd), sessionPath: row.sessionPath && this.session(row.sessionPath) }
  }

  reverse() {
    const invert = (entries: ReadonlyMap<string, string>) => new Map([...entries].map(([a, b]) => [b, a]))
    const owners = new Map([...this.owners].map(([path, cwd]) => [this.session(path), this.cwd(cwd)]))
    return new ProjectPaths(invert(this.directories), invert(this.sessions), owners)
  }
}
