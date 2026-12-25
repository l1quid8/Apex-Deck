import type { CapabilityGrant, PersonalAssistantRecord } from "../personalAssistant.ts";
/** "Always allow" answers still standing. They only matter in Ask first. */
export const neverAsk = (record: PersonalAssistantRecord): CapabilityGrant[] => (record.permissions?.grants ?? []).filter(grant => grant.mode === "always" && !grant.revoked);
