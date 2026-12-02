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

export interface Product {
  name: string
  price: number
  tags?: string[]
  discount(percent: number): number
}
