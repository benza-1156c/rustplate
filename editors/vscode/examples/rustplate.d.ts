// Type declarations for the demo templates.
//
// Nothing loads this file at render time: it is not JavaScript, it is not
// bundled and it is never evaluated. The VS Code extension reads it to complete
// fields after a `.` when a template annotates the variable, or declares it
//
// `let products: Product[]` in a template, or `declare const products` here,
// gives the template variable its type.
//
// See editors/vscode/README.md.

// The host-provided `fetch` and its axios-like response. The template
// annotates the body it reads: `let res = fetch("/api/products")`, then
// `let products: Product[] = res.data`.
interface FetchResponse<T> {
  data: T
  status: number
}

declare function fetch<T>(url: string): FetchResponse<T>

export interface Product {
  name: string
  price: number
  tags?: string[]
  discount(percent: number): number
}
