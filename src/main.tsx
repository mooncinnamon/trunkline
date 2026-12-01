import React from "react";
import ReactDOM from "react-dom/client";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import App from "./App";
import { applyTheme } from "./lib/prefs";
import { startMenuDispatch } from "./lib/menu";

applyTheme();
startMenuDispatch();

const queryClient = new QueryClient({
  defaultOptions: {
    // svn commands are local and cheap to rerun; a failed one usually needs
    // the user to act (auth, cleanup), so don't retry silently.
    queries: { retry: false, staleTime: 2_000 },
  },
});

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <QueryClientProvider client={queryClient}>
      <App />
    </QueryClientProvider>
  </React.StrictMode>,
);
