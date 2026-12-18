/// <reference types="svelte" />
/// <reference types="vite/client" />

// For plain `tsc`; svelte-check type-checks the components themselves.
declare module "*.svelte" {
  import type { Component } from "svelte";
  const component: Component<Record<string, unknown>>;
  export default component;
}
