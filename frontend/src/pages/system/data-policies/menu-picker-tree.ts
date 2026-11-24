import type { PickerNode } from "@/components/EntityTreePicker"

type MenuOption = { id: string; parentId: string | null; name: string; type: "DIR" | "MENU" }

/** 保留后台目录顺序与真实父子关系，目录仅展开，页面菜单可选。 */
export function queryMenuPickerTree(menus: MenuOption[]): PickerNode[] {
  const nodes = new Map(menus.map(menu => [menu.id, {
    id: menu.id, name: menu.name, selectable: menu.type === "MENU", children: [],
  } as PickerNode]))
  const roots: PickerNode[] = []
  for (const menu of menus) {
    const node = nodes.get(menu.id)!
    const parent = menu.parentId ? nodes.get(menu.parentId) : undefined
    if (parent) parent.children!.push(node)
    else roots.push(node)
  }
  return roots
}
