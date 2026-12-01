import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { commands } from "../../lib/bindings";
import { unwrap } from "../../lib/ipc";

export const REPOSITORIES_KEY = ["repositories"];

export function useRepositories() {
  const queryClient = useQueryClient();
  const list = useQuery({ queryKey: REPOSITORIES_KEY, queryFn: () => unwrap(commands.listRepositories()) });
  const remove = useMutation({
    mutationFn: (root: string) => unwrap(commands.removeRepository(root)),
    onSettled: () => queryClient.invalidateQueries({ queryKey: REPOSITORIES_KEY }),
  });
  return { list, remove };
}
