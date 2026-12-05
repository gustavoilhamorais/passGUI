// why: "The Inscription" (spec §7.2, copy.md ## why). [[…]] marks a brass-highlighted phrase;
// why.js splits l1–l5 into word spans and strips the markers. A no-break space (\u00a0) keeps the
// words it joins on one row, so l5 wraps at the phrase ("And a safe place / for your passwords.").
export default {
  en: {
    'why.overline': 'A simple idea',
    'why.l1': 'Some things belong to [[everyone]].',
    'why.l2': 'Water from the fountain.',
    'why.l3': 'Books at the library.',
    'why.l4': 'A bench in the square.',
    'why.l5': 'And a safe place for\u00a0your\u00a0[[passwords]].',
    'why.sr_title': 'Some things belong to everyone. Water from the fountain. Books at the library. A bench in the square. And a safe place for your passwords.',
    'why.coda': "No sign-ups, no fees, no fine print. Staying safe online is everyone's right. It can cost zero. So it does.",
    'why.footnote': "passGUI is in the public domain: anyone can use, copy, change, share, even sell it. Like Shakespeare's plays.",
    'why.footnote_link': 'Read the license',
  },
  pt: {
    'why.overline': 'Uma ideia simples',
    'why.l1': 'Tem coisa que é de [[todo mundo]].',
    'why.l2': 'A água do bebedouro.',
    'why.l3': 'O livro da biblioteca.',
    'why.l4': 'O banco da praça.',
    'why.l5': 'E um lugar seguro pras\u00a0suas\u00a0[[senhas]].',
    'why.sr_title': 'Tem coisa que é de todo mundo. A água do bebedouro. O livro da biblioteca. O banco da praça. E um lugar seguro pras suas senhas.',
    'why.coda': 'Sem cadastro, sem tarifa, sem letra miúda. Se proteger na internet é direito de todo mundo. Pode custar zero. Então, custa zero.',
    'why.footnote': 'O passGUI está em domínio público: qualquer pessoa pode usar, copiar, mudar, compartilhar e até vender. Como os livros do Machado de Assis.',
    'why.footnote_link': 'Ler a licença',
  },
};
