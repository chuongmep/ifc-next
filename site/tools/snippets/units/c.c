/* element records carry the values as they are in the file; "units" names their units */
const char *req = "{\"op\":\"units\",\"fields\":[\"Qto_WallBaseQuantities.Length\",\"Pset_WallCommon.FireRating\"]}";
ifcnext_bytes json, bin;
if (ifcnext_call(m, req, NULL, 0, &json, &bin) == IFCNEXT_OK)
    printf("%.*s\n", (int)json.len, (const char *)json.ptr);
ifcnext_free(json);
ifcnext_free(bin);
