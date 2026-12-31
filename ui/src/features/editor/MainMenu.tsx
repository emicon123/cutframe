import { useState } from "react";

import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuCheckboxItem,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuShortcut,
  DropdownMenuSub,
  DropdownMenuSubContent,
  DropdownMenuSubTrigger,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { usePreviewOccluder } from "@/features/preview/occlusion";
import { t } from "@/i18n";

import { getAction, type MenuItemView, menuModel, type MenuView, useActionContext } from "./actions";

/**
 * The main menu bar (`MENUS`), generated from the action registry.
 *
 * Shown on macOS too (task 0430): the native menu bar there (src-tauri) carries only the system
 * items (app menu with Hide and ⌘Q Quit, Edit's text Undo/Redo/Cut/Copy/Paste/Select All, Window,
 * full screen) and none of the editor's actions, so this menu does not duplicate it. Building the
 * whole registry into the native menu would need IPC for every action's state; not worth it here.
 */
export function MainMenu() {
  const menus = menuModel(useActionContext());
  return (
    <nav aria-label={t.menu.bar} className="flex items-center">
      {menus.map((menu) => (
        <MenuDropdown key={menu.id} menu={menu} />
      ))}
    </nav>
  );
}

function MenuDropdown({ menu }: { menu: MenuView }) {
  const [open, setOpen] = useState(false);
  usePreviewOccluder(open);

  return (
    <DropdownMenu open={open} onOpenChange={setOpen}>
      <DropdownMenuTrigger asChild>
        <Button variant="ghost" size="sm" data-testid={`menu-${menu.id}`}>
          {menu.label}
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="start" className="min-w-56">
        {menu.items.map((item, index) =>
          item.kind === "submenu" ? (
            <DropdownMenuSub key={item.id}>
              <DropdownMenuSubTrigger data-testid={`menu-sub-${item.id}`}>
                {item.label}
              </DropdownMenuSubTrigger>
              <DropdownMenuSubContent className="min-w-56">
                {item.items.map((entry, at) => (
                  <MenuEntry key={entry.kind === "action" ? entry.id : `sep-${at}`} item={entry} />
                ))}
              </DropdownMenuSubContent>
            </DropdownMenuSub>
          ) : (
            <MenuEntry key={item.kind === "action" ? item.id : `sep-${index}`} item={item} />
          ),
        )}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

function MenuEntry({ item }: { item: MenuItemView }) {
  if (item.kind === "separator") return <DropdownMenuSeparator />;
  const props = {
    disabled: item.disabled,
    onSelect: () => getAction(item.id).run(),
    "data-testid": `menu-item-${item.id}`,
  };
  const shortcut = item.shortcut && <DropdownMenuShortcut>{item.shortcut}</DropdownMenuShortcut>;
  return item.checked === undefined ? (
    <DropdownMenuItem {...props}>
      {item.label}
      {shortcut}
    </DropdownMenuItem>
  ) : (
    <DropdownMenuCheckboxItem {...props} checked={item.checked}>
      {item.label}
      {shortcut}
    </DropdownMenuCheckboxItem>
  );
}
