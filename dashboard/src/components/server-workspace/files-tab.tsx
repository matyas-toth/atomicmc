"use client";

import * as React from "react";
import {
  ChevronRight,
  Copy,
  Download,
  FileCode2,
  FilePlus2,
  FileText,
  Folder,
  FolderPlus,
  Home,
  MoreHorizontal,
  Pencil,
  RefreshCw,
  Save,
  Search,
  Trash2,
  Upload,
  X,
} from "lucide-react";
import { toast } from "sonner";
import {
  atomicRequest,
  DirListing,
  downloadTenantFile,
  FileContentResponse,
  FileEntry,
  fileToBase64,
  formatBytes,
  formatEpochDateTime,
  NodeConnection,
} from "@/lib/api";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Checkbox } from "@/components/ui/checkbox";
import {
  Dialog,
  DialogContent,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";

interface FilesTabProps {
  host: string;
  node: NodeConnection;
  onConfigSynced: () => void;
}

export function FilesTab({ host, node, onConfigSynced }: FilesTabProps) {
  const [cwd, setCwd] = React.useState("");
  const [listing, setListing] = React.useState<DirListing | null>(null);
  const [loading, setLoading] = React.useState(false);
  const [search, setSearch] = React.useState("");
  const [selected, setSelected] = React.useState<Set<string>>(new Set());
  const [dragging, setDragging] = React.useState(false);
  const [uploading, setUploading] = React.useState(false);

  // Code Editor state
  const [editorFile, setEditorFile] = React.useState<FileContentResponse | null>(
    null
  );
  const [editorDraft, setEditorDraft] = React.useState("");
  const [savingFile, setSavingFile] = React.useState(false);

  // Dialogs
  const [openNewFolder, setOpenNewFolder] = React.useState(false);
  const [newFolderName, setNewFolderName] = React.useState("");
  const [openNewFile, setOpenNewFile] = React.useState(false);
  const [newFileName, setNewFileName] = React.useState("");
  const [renameTarget, setRenameTarget] = React.useState<FileEntry | null>(null);
  const [renameValue, setRenameValue] = React.useState("");

  const fileInputRef = React.useRef<HTMLInputElement | null>(null);

  const loadDir = React.useCallback(
    async (targetPath: string) => {
      setLoading(true);
      try {
        const { data } = await atomicRequest<DirListing>(
          node,
          "GET",
          `/api/v1/tenants/${encodeURIComponent(
            host
          )}/files?path=${encodeURIComponent(targetPath)}`
        );
        setListing(data);
        setSelected(new Set());
      } catch (e) {
        toast.error(String(e instanceof Error ? e.message : e));
      } finally {
        setLoading(false);
      }
    },
    [host, node]
  );

  React.useEffect(() => {
    const t0 = setTimeout(() => {
      void loadDir(cwd);
    }, 0);
    return () => clearTimeout(t0);
  }, [cwd, loadDir]);

  const joinPath = (base: string, name: string) =>
    base ? `${base}/${name}` : name;

  const openFile = async (entry: FileEntry) => {
    if (entry.is_dir) {
      setCwd(entry.path);
      return;
    }
    if (!entry.is_editable) {
      toast.info(`${entry.name} is binary · use Download`);
      return;
    }
    try {
      const { data } = await atomicRequest<FileContentResponse>(
        node,
        "GET",
        `/api/v1/tenants/${encodeURIComponent(
          host
        )}/files/read?path=${encodeURIComponent(entry.path)}`
      );
      if (data.is_binary) {
        toast.info(`${entry.name} is binary`);
        return;
      }
      setEditorFile(data);
      setEditorDraft(data.content);
    } catch (e) {
      toast.error(String(e instanceof Error ? e.message : e));
    }
  };

  const saveEditorFile = React.useCallback(async () => {
    if (!editorFile) return;
    setSavingFile(true);
    try {
      await atomicRequest(
        node,
        "PUT",
        `/api/v1/tenants/${encodeURIComponent(host)}/files/write`,
        { path: editorFile.path, content: editorDraft }
      );
      setEditorFile({ ...editorFile, content: editorDraft, size: editorDraft.length });
      toast.success(`Saved ${editorFile.name}`);
      if (
        editorFile.path === "server.properties" ||
        editorFile.path.endsWith(".json")
      ) {
        onConfigSynced();
      }
      await loadDir(cwd);
    } catch (e) {
      toast.error(String(e instanceof Error ? e.message : e));
    } finally {
      setSavingFile(false);
    }
  }, [cwd, editorDraft, editorFile, host, loadDir, node, onConfigSynced]);

  React.useEffect(() => {
    if (!editorFile) return;
    const onKey = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "s") {
        e.preventDefault();
        void saveEditorFile();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [editorFile, saveEditorFile]);

  const uploadFiles = async (files: FileList | File[]) => {
    const arr = Array.from(files);
    if (arr.length === 0) return;
    setUploading(true);
    let okCount = 0;
    try {
      for (const file of arr) {
        if (file.size > 16 * 1024 * 1024) {
          toast.error(`${file.name} exceeds 16 MB`);
          continue;
        }
        const b64 = await fileToBase64(file);
        const target = joinPath(cwd, file.name);
        await atomicRequest(
          node,
          "POST",
          `/api/v1/tenants/${encodeURIComponent(host)}/files/upload`,
          { path: target, content_base64: b64 }
        );
        okCount += 1;
      }
      if (okCount > 0) {
        toast.success(`Uploaded ${okCount} file(s)`);
        await loadDir(cwd);
      }
    } catch (e) {
      toast.error(String(e instanceof Error ? e.message : e));
    } finally {
      setUploading(false);
      if (fileInputRef.current) fileInputRef.current.value = "";
    }
  };

  const createFolder = async (e: React.FormEvent) => {
    e.preventDefault();
    const clean = newFolderName.trim();
    if (!clean) return;
    try {
      await atomicRequest(
        node,
        "POST",
        `/api/v1/tenants/${encodeURIComponent(host)}/files/mkdir`,
        { path: joinPath(cwd, clean) }
      );
      toast.success(`Created ${clean}/`);
      setNewFolderName("");
      setOpenNewFolder(false);
      await loadDir(cwd);
    } catch (err) {
      toast.error(String(err instanceof Error ? err.message : err));
    }
  };

  const createFile = async (e: React.FormEvent) => {
    e.preventDefault();
    const clean = newFileName.trim();
    if (!clean) return;
    const rel = joinPath(cwd, clean);
    try {
      await atomicRequest(
        node,
        "PUT",
        `/api/v1/tenants/${encodeURIComponent(host)}/files/write`,
        { path: rel, content: "" }
      );
      setNewFileName("");
      setOpenNewFile(false);
      await loadDir(cwd);
      setEditorFile({
        path: rel,
        name: clean.split("/").pop() ?? clean,
        size: 0,
        content: "",
        is_binary: false,
      });
      setEditorDraft("");
    } catch (err) {
      toast.error(String(err instanceof Error ? err.message : err));
    }
  };

  const submitRename = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!renameTarget) return;
    const nextName = renameValue.trim();
    if (!nextName) return;
    const parent = renameTarget.path.includes("/")
      ? renameTarget.path.slice(0, renameTarget.path.lastIndexOf("/"))
      : "";
    const toPath = joinPath(parent, nextName);
    try {
      await atomicRequest(
        node,
        "POST",
        `/api/v1/tenants/${encodeURIComponent(host)}/files/rename`,
        { from: renameTarget.path, to: toPath }
      );
      toast.success(`Renamed to ${nextName}`);
      setRenameTarget(null);
      await loadDir(cwd);
    } catch (err) {
      toast.error(String(err instanceof Error ? err.message : err));
    }
  };

  const duplicateEntry = async (entry: FileEntry) => {
    const parent = entry.path.includes("/")
      ? entry.path.slice(0, entry.path.lastIndexOf("/"))
      : "";
    const dot = entry.name.lastIndexOf(".");
    const copyName =
      !entry.is_dir && dot > 0
        ? `${entry.name.slice(0, dot)}-copy${entry.name.slice(dot)}`
        : `${entry.name}-copy`;
    try {
      await atomicRequest(
        node,
        "POST",
        `/api/v1/tenants/${encodeURIComponent(host)}/files/copy`,
        { from: entry.path, to: joinPath(parent, copyName) }
      );
      toast.success(`Copied to ${copyName}`);
      await loadDir(cwd);
    } catch (err) {
      toast.error(String(err instanceof Error ? err.message : err));
    }
  };

  const deleteSingle = async (entry: FileEntry) => {
    try {
      await atomicRequest(
        node,
        "DELETE",
        `/api/v1/tenants/${encodeURIComponent(
          host
        )}/files?path=${encodeURIComponent(entry.path)}`
      );
      toast.success(`Deleted ${entry.name}`);
      await loadDir(cwd);
    } catch (err) {
      toast.error(String(err instanceof Error ? err.message : err));
    }
  };

  const deleteBulk = async () => {
    const paths = Array.from(selected);
    if (paths.length === 0) return;
    try {
      await atomicRequest(
        node,
        "POST",
        `/api/v1/tenants/${encodeURIComponent(host)}/files/bulk-delete`,
        { paths }
      );
      toast.success(`Deleted ${paths.length} item(s)`);
      await loadDir(cwd);
    } catch (err) {
      toast.error(String(err instanceof Error ? err.message : err));
    }
  };

  // ======================== CODE EDITOR VIEW ========================
  if (editorFile) {
    const dirty = editorDraft !== editorFile.content;
    const lineCount = Math.max(1, editorDraft.split("\n").length);
    return (
      <Card className="py-0 overflow-hidden">
        <div className="flex flex-wrap items-center justify-between gap-2 px-3 py-2 border-b bg-muted/20">
          <div className="flex items-center gap-2 min-w-0">
            <FileCode2 className="size-4 text-sky-400 shrink-0" />
            <span className="font-mono text-xs font-medium truncate">
              /{editorFile.path}
            </span>
            {dirty && (
              <Badge
                variant="outline"
                className="font-mono text-[10px] text-amber-400 border-amber-500/30"
              >
                Modified
              </Badge>
            )}
            <Badge variant="secondary" className="font-mono text-[10px]">
              {lineCount} lines · {formatBytes(new Blob([editorDraft]).size)}
            </Badge>
          </div>
          <div className="flex items-center gap-1.5">
            <Button
              size="sm"
              disabled={savingFile || !dirty}
              onClick={() => void saveEditorFile()}
            >
              <Save className="size-3.5 mr-1.5" />
              Save
            </Button>
            <Button
              size="sm"
              variant="outline"
              onClick={() => setEditorFile(null)}
            >
              <X className="size-3.5 mr-1" />
              Close
            </Button>
          </div>
        </div>

        <div className="flex bg-zinc-950 text-zinc-100 font-mono text-xs">
          <div
            aria-hidden="true"
            className="select-none text-right pr-3 pl-3 py-3 text-zinc-600 border-r border-zinc-800/80 leading-6 shrink-0"
          >
            {Array.from({ length: lineCount }, (_, idx) => (
              <div key={idx}>{idx + 1}</div>
            ))}
          </div>
          <textarea
            value={editorDraft}
            onChange={(e) => setEditorDraft(e.target.value)}
            spellCheck={false}
            rows={Math.max(22, Math.min(40, lineCount + 2))}
            className="w-full bg-transparent text-zinc-100 p-3 leading-6 outline-none resize-y whitespace-pre overflow-x-auto"
          />
        </div>
      </Card>
    );
  }

  // ======================== FILE BROWSER VIEW ========================
  const crumbs = cwd ? cwd.split("/").filter(Boolean) : [];
  const entries = (listing?.entries ?? []).filter((e) =>
    search.trim()
      ? e.name.toLowerCase().includes(search.trim().toLowerCase())
      : true
  );
  const allSelected =
    entries.length > 0 && entries.every((e) => selected.has(e.path));

  const toggleAll = (checked: boolean) => {
    if (checked) {
      setSelected(new Set(entries.map((e) => e.path)));
    } else {
      setSelected(new Set());
    }
  };

  const toggleOne = (path: string, checked: boolean) => {
    setSelected((prev) => {
      const next = new Set(prev);
      if (checked) next.add(path);
      else next.delete(path);
      return next;
    });
  };

  return (
    <div
      className="space-y-3 relative"
      onDragOver={(e) => {
        e.preventDefault();
        setDragging(true);
      }}
      onDragLeave={(e) => {
        if (e.currentTarget === e.target) setDragging(false);
      }}
      onDrop={(e) => {
        e.preventDefault();
        setDragging(false);
        if (e.dataTransfer.files?.length) {
          void uploadFiles(e.dataTransfer.files);
        }
      }}
    >
      {dragging && (
        <div className="absolute inset-0 z-20 rounded-xl border-2 border-dashed border-primary bg-background/85 backdrop-blur-xs flex items-center justify-center pointer-events-none">
          <div className="flex items-center gap-2 font-mono text-sm font-semibold">
            <Upload className="size-4" />
            Drop files into /{cwd}
          </div>
        </div>
      )}

      {/* Toolbar */}
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-center gap-1 flex-wrap font-mono text-xs">
          <Button
            size="xs"
            variant={cwd === "" ? "secondary" : "ghost"}
            onClick={() => setCwd("")}
          >
            <Home className="size-3.5" />
          </Button>
          {crumbs.map((seg, i) => {
            const target = crumbs.slice(0, i + 1).join("/");
            const last = i === crumbs.length - 1;
            return (
              <React.Fragment key={target}>
                <ChevronRight className="size-3.5 text-muted-foreground" />
                <Button
                  size="xs"
                  variant={last ? "secondary" : "ghost"}
                  className="font-mono text-xs"
                  onClick={() => setCwd(target)}
                >
                  {seg}
                </Button>
              </React.Fragment>
            );
          })}
          {listing && (
            <Badge variant="outline" className="ml-2 font-mono text-[10px]">
              {formatBytes(listing.total_bytes)}
            </Badge>
          )}
        </div>

        <div className="flex flex-wrap items-center gap-1.5">
          <div className="relative w-44">
            <Search className="size-3.5 absolute left-2.5 top-1/2 -translate-y-1/2 text-muted-foreground" />
            <Input
              value={search}
              onChange={(e) => setSearch(e.target.value)}
              placeholder="Filter..."
              className="h-8 pl-8 font-mono text-xs"
            />
          </div>

          {selected.size > 0 && (
            <Button size="sm" variant="destructive" onClick={deleteBulk}>
              <Trash2 className="size-3.5 mr-1.5" />
              Delete ({selected.size})
            </Button>
          )}

          <input
            ref={fileInputRef}
            type="file"
            multiple
            className="hidden"
            onChange={(e) => {
              if (e.target.files) void uploadFiles(e.target.files);
            }}
          />
          <Button
            size="sm"
            variant="outline"
            disabled={uploading}
            onClick={() => fileInputRef.current?.click()}
          >
            <Upload className="size-3.5 mr-1.5" />
            {uploading ? "Uploading..." : "Upload"}
          </Button>
          <Button
            size="sm"
            variant="outline"
            onClick={() => {
              setNewFolderName("");
              setOpenNewFolder(true);
            }}
          >
            <FolderPlus className="size-3.5 mr-1.5" />
            Folder
          </Button>
          <Button
            size="sm"
            onClick={() => {
              setNewFileName("");
              setOpenNewFile(true);
            }}
          >
            <FilePlus2 className="size-3.5 mr-1.5" />
            New File
          </Button>
          <Button
            size="icon-sm"
            variant="ghost"
            disabled={loading}
            onClick={() => void loadDir(cwd)}
          >
            <RefreshCw className={`size-3.5 ${loading ? "animate-spin" : ""}`} />
          </Button>
        </div>
      </div>

      {/* Directory Table */}
      <Card className="py-0 overflow-hidden">
        <Table>
          <TableHeader>
            <TableRow>
              <TableHead className="w-9">
                <Checkbox
                  checked={allSelected}
                  onCheckedChange={(v) => toggleAll(Boolean(v))}
                />
              </TableHead>
              <TableHead>Name</TableHead>
              <TableHead className="w-[100px]">Size</TableHead>
              <TableHead className="w-[165px]">Modified</TableHead>
              <TableHead className="w-[70px] text-right">Actions</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {cwd !== "" && (
              <TableRow
                className="cursor-pointer"
                onClick={() => {
                  const parts = cwd.split("/").filter(Boolean);
                  parts.pop();
                  setCwd(parts.join("/"));
                }}
              >
                <TableCell />
                <TableCell className="font-mono text-xs flex items-center gap-2 text-muted-foreground">
                  <Folder className="size-4 text-amber-400" />
                  ..
                </TableCell>
                <TableCell />
                <TableCell />
                <TableCell />
              </TableRow>
            )}
            {entries.length === 0 ? (
              <TableRow>
                <TableCell
                  colSpan={5}
                  className="h-28 text-center font-mono text-xs text-muted-foreground"
                >
                  Empty directory · drop files here or click Upload
                </TableCell>
              </TableRow>
            ) : (
              entries.map((entry) => (
                <TableRow
                  key={entry.path}
                  className="cursor-pointer"
                  onClick={() => void openFile(entry)}
                >
                  <TableCell onClick={(e) => e.stopPropagation()}>
                    <Checkbox
                      checked={selected.has(entry.path)}
                      onCheckedChange={(v) => toggleOne(entry.path, Boolean(v))}
                    />
                  </TableCell>
                  <TableCell className="font-mono text-xs font-medium">
                    <div className="flex items-center gap-2">
                      {entry.is_dir ? (
                        <Folder className="size-4 text-amber-400 shrink-0" />
                      ) : entry.is_editable ? (
                        <FileCode2 className="size-4 text-sky-400 shrink-0" />
                      ) : (
                        <FileText className="size-4 text-muted-foreground shrink-0" />
                      )}
                      <span className="truncate">{entry.name}</span>
                    </div>
                  </TableCell>
                  <TableCell className="font-mono text-xs text-muted-foreground">
                    {entry.is_dir ? "—" : formatBytes(entry.size)}
                  </TableCell>
                  <TableCell className="font-mono text-xs text-muted-foreground">
                    {formatEpochDateTime(entry.modified)}
                  </TableCell>
                  <TableCell
                    className="text-right"
                    onClick={(e) => e.stopPropagation()}
                  >
                    <DropdownMenu>
                      <DropdownMenuTrigger
                        render={<Button size="icon-xs" variant="ghost" />}
                      >
                        <MoreHorizontal className="size-3.5" />
                      </DropdownMenuTrigger>
                      <DropdownMenuContent align="end">
                        {!entry.is_dir && entry.is_editable && (
                          <DropdownMenuItem onClick={() => void openFile(entry)}>
                            <FileCode2 className="size-3.5 mr-2" />
                            Edit
                          </DropdownMenuItem>
                        )}
                        <DropdownMenuItem
                          onClick={() => {
                            setRenameTarget(entry);
                            setRenameValue(entry.name);
                          }}
                        >
                          <Pencil className="size-3.5 mr-2" />
                          Rename
                        </DropdownMenuItem>
                        <DropdownMenuItem
                          onClick={() => void duplicateEntry(entry)}
                        >
                          <Copy className="size-3.5 mr-2" />
                          Duplicate
                        </DropdownMenuItem>
                        {!entry.is_dir && (
                          <DropdownMenuItem
                            onClick={() =>
                              void downloadTenantFile(
                                node,
                                host,
                                entry.path,
                                entry.name
                              ).catch((err) =>
                                toast.error(
                                  String(err instanceof Error ? err.message : err)
                                )
                              )
                            }
                          >
                            <Download className="size-3.5 mr-2" />
                            Download
                          </DropdownMenuItem>
                        )}
                        <DropdownMenuSeparator />
                        <DropdownMenuItem
                          variant="destructive"
                          onClick={() => void deleteSingle(entry)}
                        >
                          <Trash2 className="size-3.5 mr-2" />
                          Delete
                        </DropdownMenuItem>
                      </DropdownMenuContent>
                    </DropdownMenu>
                  </TableCell>
                </TableRow>
              ))
            )}
          </TableBody>
        </Table>
      </Card>

      {/* New Folder Dialog */}
      <Dialog open={openNewFolder} onOpenChange={setOpenNewFolder}>
        <DialogContent className="sm:max-w-sm">
          <DialogHeader>
            <DialogTitle>New Folder</DialogTitle>
          </DialogHeader>
          <form onSubmit={createFolder} className="space-y-4">
            <div className="space-y-1.5">
              <Label htmlFor="mkdir-name">Name</Label>
              <Input
                id="mkdir-name"
                value={newFolderName}
                onChange={(e) => setNewFolderName(e.target.value)}
                placeholder="config"
                className="font-mono text-xs"
                autoFocus
                required
              />
            </div>
            <DialogFooter>
              <Button
                type="button"
                variant="outline"
                onClick={() => setOpenNewFolder(false)}
              >
                Cancel
              </Button>
              <Button type="submit">Create</Button>
            </DialogFooter>
          </form>
        </DialogContent>
      </Dialog>

      {/* New File Dialog */}
      <Dialog open={openNewFile} onOpenChange={setOpenNewFile}>
        <DialogContent className="sm:max-w-sm">
          <DialogHeader>
            <DialogTitle>New File</DialogTitle>
          </DialogHeader>
          <form onSubmit={createFile} className="space-y-4">
            <div className="space-y-1.5">
              <Label htmlFor="mkfile-name">Name</Label>
              <Input
                id="mkfile-name"
                value={newFileName}
                onChange={(e) => setNewFileName(e.target.value)}
                placeholder="plugin.yml"
                className="font-mono text-xs"
                autoFocus
                required
              />
            </div>
            <DialogFooter>
              <Button
                type="button"
                variant="outline"
                onClick={() => setOpenNewFile(false)}
              >
                Cancel
              </Button>
              <Button type="submit">Create</Button>
            </DialogFooter>
          </form>
        </DialogContent>
      </Dialog>

      {/* Rename Dialog */}
      <Dialog
        open={Boolean(renameTarget)}
        onOpenChange={(v) => {
          if (!v) setRenameTarget(null);
        }}
      >
        <DialogContent className="sm:max-w-sm">
          <DialogHeader>
            <DialogTitle>Rename</DialogTitle>
          </DialogHeader>
          <form onSubmit={submitRename} className="space-y-4">
            <div className="space-y-1.5">
              <Label htmlFor="rename-val">Name</Label>
              <Input
                id="rename-val"
                value={renameValue}
                onChange={(e) => setRenameValue(e.target.value)}
                className="font-mono text-xs"
                autoFocus
                required
              />
            </div>
            <DialogFooter>
              <Button
                type="button"
                variant="outline"
                onClick={() => setRenameTarget(null)}
              >
                Cancel
              </Button>
              <Button type="submit">Rename</Button>
            </DialogFooter>
          </form>
        </DialogContent>
      </Dialog>
    </div>
  );
}
