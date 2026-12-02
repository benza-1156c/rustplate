// Type declarations for the demo templates.
//
// This is a normal TypeScript declaration file: VS Code's own TypeScript
// support completes it while you write (typing `name: ` suggests types), and
// the Rustplate extension reads it for completion and hover.
//
// Nothing here is compiled, bundled or loaded at render time. `declare const`
// is how a template variable gets its type without a comment in the template.

// The host-provided `fetch` and its axios-like response. The template
// annotates the body it reads: `let res = fetch("/api/products")`, then
// `let products: Product[] = res.data`.
interface FetchResponse<T> {
  data: T
  status: number
}

declare function fetch<T>(url: string): FetchResponse<T>

interface Product {
  name: string
  price: number
  tags?: string[]
}

declare const products: Product[]
