import { useAuthStore } from "@/stores/auth"
import { MemberManagementPage } from "../users/UsersPage"

export default function CustomersPage() {
  const namespace = useAuthStore(state => state.contextKey)
  return <MemberManagementPage key={`${namespace}:CUSTOMER`} memberType="CUSTOMER" />
}
