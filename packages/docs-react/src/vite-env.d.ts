/// <reference types="vite/client" />
import type { DetailedHTMLProps, HTMLAttributes } from "react";
import type { DocsChrome, FOfficeDocsElement } from "@f-office/docs";

declare module "react" {
  namespace JSX {
    interface IntrinsicElements {
      "f-office-docs": DetailedHTMLProps<
        HTMLAttributes<FOfficeDocsElement>,
        FOfficeDocsElement
      > & {
        chrome?: DocsChrome;
        locale?: string;
        zoom?: string;
        target?: string;
        module?: string;
        wasm?: string;
        dictionaries?: string;
        "read-only"?: string;
        "outline-button"?: string;
        "print-copies"?: string;
      };
    }
  }
}
